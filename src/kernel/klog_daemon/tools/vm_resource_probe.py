import argparse
import json
import os
from pathlib import Path
import stat
import subprocess
import time

from vm_network_fault import save, validate_owner

MIB = 1024 * 1024
INTERVAL = 0.1
MAX_SECONDS = 900


def memory(path=Path('/proc/meminfo')):
    return {line.split(':')[0]: int(line.split()[1]) * 1024 for line in path.read_text().splitlines() if line.startswith(('MemTotal:', 'MemAvailable:', 'SwapTotal:', 'SwapFree:'))}


def validate(args):
    if args.run.resolve() != args.run or not args.run.is_dir():
        raise ValueError('noncanonical resource run')
    validate_owner(args.run, args.node, args.vmid, args.data_uuid, json.loads(Path('/etc/klog-lab.json').read_text()), Path('/var/lib/klog-lab/active-run/owner').read_text())
    mounted = subprocess.check_output(['findmnt', '-n', '-o', 'UUID', '-T', str(args.run)], text=True, timeout=5).strip()
    if mounted != args.data_uuid:
        raise ValueError('resource run moved outside the dedicated data volume')


def admission(run, entries=20000):
    if entries not in [20000, 100000]:
        raise ValueError("unsupported large-state scale")
    large = entries == 100000
    disk_required = (4096 if large else 3072) * MIB
    temporary = (1024 if large else 512) * MIB
    live = (1024 if large else 512) * MIB
    mem = memory()
    disk = os.statvfs(run)
    available = disk.f_bavail * disk.f_frsize
    if mem['MemAvailable'] < 1024 * MIB or available < disk_required:
        raise ValueError(f'{entries//1000}k baseline requires 1 GiB available memory and {disk_required//(1024*MIB)} GiB free data space')
    return {'memory': mem, 'disk_free_bytes': available, 'minimum_memory_bytes': 1024 * MIB, 'entries': entries, 'minimum_disk_bytes': disk_required, 'snapshot_temporary_budget_bytes': temporary, 'live_and_wal_allowance_bytes': live, 'artifacts_allowance_bytes': 512 * MIB, 'safety_margin_bytes': 1536 * MIB}


def directory_bytes(root):
    totals = dict.fromkeys(['logical_bytes', 'allocated_bytes', 'raft_bytes', 'active_generation_bytes', 'inactive_generation_bytes', 'snapshot_work_bytes', 'snapshot_files_bytes', 'snapshot_staging_bytes'], 0)
    pointer = root / 'state_store.rocks/CURRENT_STATE'
    active = pointer.read_text().splitlines()[1] if pointer.exists() else None
    pending = [root]
    seen = set()
    while pending:
        directory = pending.pop()
        try:
            entries = list(directory.iterdir())
        except FileNotFoundError:
            continue
        for path in entries:
            try:
                info = path.lstat()
            except FileNotFoundError:
                continue
            if stat.S_ISLNK(info.st_mode):
                raise ValueError('resource traversal refuses symlinks')
            if stat.S_ISDIR(info.st_mode):
                pending.append(path)
            elif stat.S_ISREG(info.st_mode):
                parts = path.relative_to(root).parts
                totals['logical_bytes'] += info.st_size
                inode = (info.st_dev, info.st_ino)
                if inode not in seen:
                    totals['allocated_bytes'] += info.st_blocks * 512
                    seen.add(inode)
                if parts[0] == 'raft_log.rocks':
                    totals['raft_bytes'] += info.st_size
                if len(parts) >= 3 and parts[:2] == ('state_store.rocks', 'generations'):
                    totals['active_generation_bytes' if parts[2] == active else 'inactive_generation_bytes'] += info.st_size
                if '.snapshot-work' in parts:
                    totals['snapshot_work_bytes'] += info.st_size
                if parts[0] == 'snapshots':
                    totals['snapshot_files_bytes'] += info.st_size
                    if path.name.startswith('.') or path.name == 'snapshot.temp':
                        totals['snapshot_staging_bytes'] += info.st_size
    return totals


def process(pid, start_ticks):
    root = Path('/proc') / str(pid)
    if (root / 'stat').read_text().split()[21] != start_ticks:
        raise ValueError('daemon PID was reused')
    fields = {line.split(':')[0]: int(line.split()[1]) * 1024 for line in (root / 'status').read_text().splitlines() if line.startswith(('VmRSS:', 'VmHWM:'))}
    if set(fields) != {'VmRSS', 'VmHWM'}:
        raise ValueError('daemon memory sample missing')
    return fields


def check_limits(sample):
    if sample['VmRSS'] > 1536 * MIB or sample['MemAvailable'] < 256 * MIB or sample['disk_free_bytes'] < 1024 * MIB:
        raise ValueError('runtime resource headroom exhausted; stop this scale')


def sample(run, pid, ticks):
    disk = os.statvfs(run)
    values = {**process(pid, ticks), **memory(), **directory_bytes(run / 'data'), 'disk_free_bytes': disk.f_bavail * disk.f_frsize}
    values['temporary_logical_bytes'] = sum(values[key] for key in ['inactive_generation_bytes', 'snapshot_work_bytes', 'snapshot_staging_bytes'])
    check_limits(values)
    return values


def monitor(args):
    report = {'schema_version': 1, 'status': 'running', 'node': args.node, 'interval_seconds': INTERVAL, 'max_seconds': MAX_SECONDS, 'phases': {}, 'samples': 0}
    destination = args.run / 'resources.json'
    if destination.exists():
        raise ValueError('resource monitor output already exists')
    save(destination, report)
    started = time.monotonic()
    try:
        pid = int(subprocess.check_output(['systemctl', 'show', 'klog-lab.service', '-p', 'MainPID', '--value'], text=True, timeout=5))
        ticks = (Path('/proc') / str(pid) / 'stat').read_text().split()[21]
        report.update(pid=pid, start_ticks=ticks, boot_id=Path('/proc/sys/kernel/random/boot_id').read_text().strip())
        with (args.run / 'resource-samples.jsonl').open('x') as output:
            while time.monotonic() - started < MAX_SECONDS:
                iteration = time.monotonic()
                owner = Path('/var/lib/klog-lab/active-run/owner').read_text().strip()
                if owner != str(args.run):
                    raise ValueError('resource monitor owner changed')
                phase = (args.run / 'resource-phase').read_text().strip()
                if phase not in ['baseline', 'offline_write', 'pre_catchup', 'catchup', 'verification', 'stop']:
                    raise ValueError('unknown resource phase')
                if phase == 'stop':
                    report['status'] = 'complete'
                    break
                values = sample(args.run, pid, ticks)
                output.write(json.dumps({'elapsed_seconds': iteration - started, 'unix_seconds': time.time(), 'phase': phase, **values}) + '\n')
                output.flush()
                report['last'] = {'phase': phase, **values}
                report['samples'] += 1
                peaks = report['phases'].setdefault(phase, {'samples': 0, 'max_gap_ms': 0, 'first_elapsed_seconds': iteration - started})
                peaks['samples'] += 1
                peaks['last_elapsed_seconds'] = iteration - started
                peaks['max_gap_ms'] = max(peaks['max_gap_ms'], (iteration - peaks.get('_last_tick', iteration)) * 1000)
                peaks['_last_tick'] = iteration
                for key, value in values.items():
                    if key in ['MemAvailable', 'disk_free_bytes', 'SwapFree']:
                        peaks[key + '_min'] = min(peaks.get(key + '_min', value), value)
                    else:
                        peaks[key + '_peak'] = max(peaks.get(key + '_peak', 0), value)
                save(destination, report)
                time.sleep(max(0, INTERVAL - (time.monotonic() - iteration)))
            else:
                raise TimeoutError('resource monitor exceeded its bounded window')
    except Exception as error:
        report.update(status='failed', error=str(error))
    finally:
        report['elapsed_seconds'] = time.monotonic() - started
        for phase in report['phases'].values():
            phase.pop('_last_tick', None)
        save(destination, report)
    return report


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('action', choices=['preflight', 'monitor'])
    parser.add_argument('--run', type=Path, required=True)
    parser.add_argument('--node', type=int, required=True)
    parser.add_argument('--vmid', type=int, required=True)
    parser.add_argument('--data-uuid', required=True)
    parser.add_argument('--entries', type=int, choices=[20000, 100000], default=20000)
    args = parser.parse_args()
    os.umask(0o077)
    validate(args)
    if args.action == 'preflight':
        print(json.dumps(admission(args.run, args.entries)))
        return 0
    report = monitor(args)
    print(json.dumps({'status': report['status'], 'samples': report['samples']}))
    return 0 if report['status'] == 'complete' else 1


if __name__ == '__main__':
    raise SystemExit(main())
