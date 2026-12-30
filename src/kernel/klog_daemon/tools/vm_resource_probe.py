import argparse
import json
import os
import re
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


def admission_values(mem, available, entries=20000):
    budgets = {20000: (1024, 512, 512, 512, 1536), 100000: (1024, 1024, 1024, 512, 1536), 500000: (1280, 8192, 4096, 2048, 2048)}
    if entries not in budgets:
        raise ValueError("unsupported large-state scale")
    memory_required, temporary, live, artifacts, margin = [v * MIB for v in budgets[entries]]
    disk_required = temporary + live + artifacts + margin
    if mem['MemAvailable'] < memory_required or available < disk_required:
        raise ValueError(f'{entries//1000}k baseline requires {memory_required//MIB} MiB available memory and {disk_required//(1024*MIB)} GiB free data space')
    return {'memory': mem, 'disk_free_bytes': available, 'minimum_memory_bytes': memory_required, 'entries': entries, 'minimum_disk_bytes': disk_required, 'snapshot_temporary_budget_bytes': temporary, 'live_and_wal_allowance_bytes': live, 'artifacts_allowance_bytes': artifacts, 'safety_margin_bytes': margin}


def admission(run, entries=20000):
    disk = os.statvfs(run)
    return admission_values(memory(), disk.f_bavail * disk.f_frsize, entries)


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
    limits = next(line.split()[3:5] for line in (root / 'limits').read_text().splitlines() if line.startswith('Max open files'))
    fields.update(open_fds=sum(1 for _ in (root / 'fd').iterdir()),
                  nofile_soft=-1 if limits[0] == 'unlimited' else int(limits[0]),
                  nofile_hard=-1 if limits[1] == 'unlimited' else int(limits[1]))
    if (root / 'stat').read_text().split()[21] != start_ticks:
        raise ValueError('daemon PID was reused during sampling')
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


def failure_context(run):
    context = {}
    try:
        with (run / 'daemon.log').open('rb') as log:
            log.seek(0, os.SEEK_END)
            log.seek(max(0, log.tell() - 65536))
            lines = re.sub(r'\x1b\[[0-9;]*m', '', log.read(65536).decode(errors='replace')).splitlines()
        errors = [line for line in lines if '[ERROR]' in line or 'ERROR' in line]
        context['daemon_errors'] = [line[:2000] for line in errors[-6:]]
        failures = [line for line in errors if 'klog daemon failed:' in line or 'Stopping klog:' in line]
        if failures:
            context['daemon_failure'] = failures[-1][:2000]
    except OSError as error:
        context['daemon_log_error'] = str(error)
    try:
        fields = ['ActiveState', 'Result', 'MainPID', 'ExecMainPID', 'ExecMainCode', 'ExecMainStatus', 'ExecMainExitTimestamp', 'LimitNOFILE', 'LimitNOFILESoft']
        args = ['systemctl', 'show', 'klog-lab.service']
        for field in fields:
            args.extend(['-p', field])
        output = subprocess.check_output(args, text=True, timeout=5)
        context['service'] = dict(line.split('=', 1) for line in output.splitlines() if '=' in line and line.split('=', 1)[0] in fields)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        context['service_query_error'] = str(error)
    return context


def monitor(args):
    max_seconds = getattr(args, 'max_seconds', MAX_SECONDS)
    if not 0 <= max_seconds <= 95400:
        raise ValueError('resource observation window exceeds 26.5 hours')
    report = {'schema_version': 1, 'status': 'running', 'node': args.node, 'interval_seconds': INTERVAL, 'max_seconds': max_seconds, 'phases': {}, 'samples': 0}
    destination = args.run / 'resources.json'
    if destination.exists():
        raise ValueError('resource monitor output already exists')
    save(destination, report)
    started = time.monotonic()
    try:
        pid = int(subprocess.check_output(['systemctl', 'show', 'klog-lab.service', '-p', 'MainPID', '--value'], text=True, timeout=5))
        ticks = (Path('/proc') / str(pid) / 'stat').read_text().split()[21]
        report.update(pid=pid, start_ticks=ticks, boot_id=Path('/proc/sys/kernel/random/boot_id').read_text().strip())
        previous_iteration = None
        with (args.run / 'resource-samples.jsonl').open('x') as output:
            while time.monotonic() - started < max_seconds:
                iteration = time.monotonic()
                owner = Path('/var/lib/klog-lab/active-run/owner').read_text().strip()
                if owner != str(args.run):
                    raise ValueError('resource monitor owner changed')
                phase = (args.run / 'resource-phase').read_text().strip()
                if phase not in ['baseline', 'offline_write', 'pre_catchup', 'catchup', 'verification', 'soak', 'stop']:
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
                peaks['max_gap_ms'] = max(peaks['max_gap_ms'], 0 if previous_iteration is None else (iteration - previous_iteration) * 1000)
                previous_iteration = iteration
                for key, value in values.items():
                    if key in ['MemAvailable', 'disk_free_bytes', 'SwapFree']:
                        peaks[key + '_min'] = min(peaks.get(key + '_min', value), value)
                    else:
                        peaks[key + '_peak'] = max(peaks.get(key + '_peak', value), value)
                save(destination, report)
                time.sleep(max(0, INTERVAL - (time.monotonic() - iteration)))
            else:
                raise TimeoutError('resource monitor exceeded its bounded window')
    except Exception as error:
        report.update(status='failed', error=str(error), **failure_context(args.run))
    finally:
        report['elapsed_seconds'] = time.monotonic() - started
        save(destination, report)
    return report


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('action', choices=['preflight', 'monitor'])
    parser.add_argument('--run', type=Path, required=True)
    parser.add_argument('--node', type=int, required=True)
    parser.add_argument('--vmid', type=int, required=True)
    parser.add_argument('--data-uuid', required=True)
    parser.add_argument('--entries', type=int, choices=[20000, 100000, 500000], default=20000)
    parser.add_argument('--max-seconds', type=int, default=MAX_SECONDS)
    args = parser.parse_args()
    if not 1 <= args.max_seconds <= 95400:
        parser.error('max-seconds must be in 1..95400')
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
