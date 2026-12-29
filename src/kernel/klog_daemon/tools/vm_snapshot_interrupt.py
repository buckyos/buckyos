import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import time
import uuid

from vm_network_fault import save
from vm_resource_probe import directory_bytes, process, validate


def pointer(root):
    text = (root / 'CURRENT_STATE').read_text()
    lines = text.splitlines()
    if len(lines) != 2 or lines[0] != 'KLOG_STATE_LAYOUT_1' or not lines[1].startswith('gen-'):
        raise ValueError('invalid state pointer')
    uuid.UUID(lines[1][4:])
    return text, lines[1]


def candidates(root, active):
    result = []
    for path in (root / 'generations').iterdir():
        if path.is_symlink() or not path.is_dir() or not path.name.startswith('gen-'):
            raise ValueError('invalid generation path')
        uuid.UUID(path.name[4:])
        if path.name != active and any(path.iterdir()):
            result.append(path.name)
    return sorted(result)


def check_process(run, pid, ticks):
    if pid <= 1:
        raise ValueError('invalid daemon PID')
    proc = Path('/proc') / str(pid)
    if proc.stat().st_uid != os.getuid() or (proc / 'stat').read_text().split()[21] != ticks:
        raise ValueError('daemon PID ownership or lifetime changed')
    if (proc / 'exe').resolve() != Path('/home/bucky/klog-lab/klog_daemon'):
        raise ValueError('unexpected executable')
    environment = (proc / 'environ').read_bytes().split(b'\0')
    if f'KLOG_CONFIG_FILE={run}/node.toml'.encode() not in environment:
        raise ValueError('daemon does not belong to this run')
    return (proc / 'stat').read_text().split()[2]


def resume(run, pid, ticks):
    try:
        if check_process(run, pid, ticks) in ['T', 't']:
            os.kill(pid, signal.SIGCONT)
    except (FileNotFoundError, ProcessLookupError):
        pass


def owner_matches(run):
    return Path('/var/lib/klog-lab/active-run/owner').read_text().strip() == str(run)


def watch(args):
    root = args.run / 'data/state_store.rocks'
    before, active = pointer(root)
    if candidates(root, active):
        raise ValueError('preexisting inactive generation')
    pid = int(subprocess.check_output(['systemctl', 'show', 'klog-lab.service', '-p', 'MainPID', '--value'], text=True, timeout=5))
    ticks = (Path('/proc') / str(pid) / 'stat').read_text().split()[21]
    check_process(args.run, pid, ticks)
    destination = args.run / f'interrupt-{args.cycle}.json'
    command = args.run / f'interrupt-{args.cycle}.command'
    if destination.exists() or command.exists():
        raise ValueError('interruption output already exists')
    report = {'schema_version': 1, 'status': 'armed', 'cycle': args.cycle, 'pid': pid, 'start_ticks': ticks, 'pointer_before': before, 'armed_unix_seconds': time.time()}
    save(destination, report)
    stopped = False
    try:
        deadline = time.monotonic() + 120
        while time.monotonic() < deadline:
            if not owner_matches(args.run):
                raise ValueError('interruption run owner changed')
            check_process(args.run, pid, ticks)
            if command.exists():
                raise RuntimeError('interruption cancelled before capture')
            found = candidates(root, active)
            if found:
                stopped = True
                os.kill(pid, signal.SIGSTOP)
                wait = time.monotonic() + 2
                while check_process(args.run, pid, ticks) not in ['T', 't']:
                    if time.monotonic() > wait:
                        raise TimeoutError('daemon did not stop')
                    time.sleep(0.005)
                if pointer(root)[0] != before:
                    raise RuntimeError('missed prepublication installation window')
                found = candidates(root, active)
                if not found:
                    raise RuntimeError('candidate disappeared before capture')
                report.update(status='stopped', candidates=found, pointer_stopped=pointer(root)[0], stopped_unix_seconds=time.time(), resources={**process(pid, ticks), **directory_bytes(args.run / 'data')})
                save(destination, report)
                break
            if pointer(root)[0] != before:
                raise RuntimeError('snapshot published without capturing candidate')
            time.sleep(0.005)
        else:
            raise TimeoutError('installation candidate not observed')
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            if not owner_matches(args.run):
                raise ValueError('interruption run owner changed')
            check_process(args.run, pid, ticks)
            if command.exists():
                if command.read_text().strip() != 'kill':
                    raise RuntimeError('interruption cancelled after capture')
                if pointer(root)[0] != before:
                    raise RuntimeError('pointer changed while stopped')
                validate(args)
                os.kill(pid, signal.SIGKILL)
                stopped = False
                report.update(status='killed', killed_unix_seconds=time.time())
                save(destination, report)
                return report
            time.sleep(0.05)
        raise TimeoutError('controller did not authorize captured kill')
    except BaseException as error:
        report.update(status='failed', error=str(error))
        save(destination, report)
        raise
    finally:
        if stopped:
            resume(args.run, pid, ticks)


def cleanup(args):
    results = []
    for path in sorted(args.run.glob('interrupt-*.json')):
        report = json.loads(path.read_text())
        if report['status'] in ['armed', 'stopped']:
            command = args.run / f"interrupt-{int(report['cycle'])}.command"
            command.write_text('cancel')
            resume(args.run, report['pid'], report['start_ticks'])
            deadline = time.monotonic() + 3
            while json.loads(path.read_text())['status'] in ['armed', 'stopped'] and time.monotonic() < deadline:
                time.sleep(0.05)
            if json.loads(path.read_text())['status'] in ['armed', 'stopped']:
                raise RuntimeError('interruption worker has not stopped; retain owner')
        results.append(json.loads(path.read_text()))
    return {'interruptions': results}


def interrupted(signum, _frame):
    raise RuntimeError(f'interruption worker received signal {signum}')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('action', choices=['watch', 'cleanup'])
    parser.add_argument('--run', type=Path, required=True)
    parser.add_argument('--node', type=int, required=True)
    parser.add_argument('--vmid', type=int, required=True)
    parser.add_argument('--data-uuid', required=True)
    parser.add_argument('--cycle', type=int, choices=[0, 1, 2, 3], default=0)
    args = parser.parse_args()
    os.umask(0o077)
    validate(args)
    for signum in [signal.SIGHUP, signal.SIGTERM, signal.SIGINT]:
        signal.signal(signum, interrupted)
    if args.action == 'watch' and args.cycle == 0:
        raise ValueError('watch requires a cycle')
    print(json.dumps(watch(args) if args.action == 'watch' else cleanup(args)))


if __name__ == '__main__':
    main()
