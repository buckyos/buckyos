import argparse
import errno
import fcntl
import json
import mmap
import os
from pathlib import Path
import pwd
import re
import shutil
import signal
import subprocess
import sys
import time

from vm_network_fault import save, validate_owner

IMAGE_BYTES = 128 * 1024 * 1024
AREAS = {'raft': 'raft_log.rocks', 'state': 'state_store.rocks', 'snapshot-build': 'snapshots', 'snapshot-receive': 'snapshots', 'snapshot-install': 'state_store.rocks'}


def execute(command, timeout=20, accepted=(0,)):
    result = subprocess.run(command, capture_output=True, text=True, timeout=timeout)
    if result.returncode not in accepted:
        raise RuntimeError(f'{command[0]} failed ({result.returncode}): {result.stderr[-3000:]} {result.stdout[-1000:]}')
    return result.stdout.strip()


def read_state(args):
    state = json.loads((args.run / 'storage-state.json').read_text())
    if state['run'] != str(args.run) or state['area'] not in AREAS or state['image_bytes'] != IMAGE_BYTES:
        raise ValueError('foreign storage state')
    token = args.run.name[4:]
    if state['unit'] != f'klog-volume-{token}-{args.node}' or state['dm'] != f'klog-{token}-{args.node}' or state['dm_uuid'] != f'KLOG-{token}-{args.node}':
        raise ValueError('unexpected device or service identity')
    return state


def write_state(args, state):
    save(args.run / 'storage-state.json', state)


def paths(args, state):
    base = args.run / 'storage'
    return base / 'volume.img', base / 'volume', args.run / 'data' / AREAS[state['area']]


def active():
    return execute(['systemctl', 'show', 'klog-lab.service', '-p', 'ActiveState', '--value'])


def require_stopped():
    if active() not in ['inactive', 'failed']:
        raise ValueError('stop the owned daemon before changing its storage mount')


def validate_image(image):
    if image.is_symlink() or not image.is_file() or image.stat().st_size != IMAGE_BYTES:
        raise ValueError('only the owned bounded regular image is allowed')


def validate_devices(args, state):
    image, _, _ = paths(args, state)
    validate_image(image)
    if not re.fullmatch(r'/dev/loop[0-9]+', state['loop']):
        raise ValueError('invalid loop device')
    rows = json.loads(execute(['losetup', '-J', '-l', '-O', 'NAME,BACK-FILE', state['loop']]))['loopdevices']
    if len(rows) != 1 or rows[0]['name'] != state['loop'] or rows[0]['back-file'] != str(image):
        raise ValueError('loop belongs to a different image')
    identity = execute(['dmsetup', 'info', '-c', '--noheadings', '-o', 'uuid', state['dm']])
    if identity != state['dm_uuid']:
        raise ValueError('device-mapper UUID mismatch')
    device = os.stat(state['loop']).st_rdev
    expected = f"0 {IMAGE_BYTES // 512} linear {os.major(device)}:{os.minor(device)} 0"
    table = execute(['dmsetup', 'table', state['dm']])
    if table.split() not in [expected.split(), mapping(state, True).split()]:
        raise ValueError('device-mapper table no longer belongs to this fault')


def mapping(state, failed=False):
    return f'0 {IMAGE_BYTES // 512} error' if failed else f"0 {IMAGE_BYTES // 512} linear {state['loop']} 0"


def switch(args, state, failed):
    validate_devices(args, state)
    execute(['dmsetup', 'suspend', '--noflush', '--nolockfs', state['dm']])
    try:
        execute(['dmsetup', 'reload', state['dm'], '--table', mapping(state, failed)])
    finally:
        execute(['dmsetup', 'resume', state['dm']])


def mounted(path):
    result = subprocess.run(['findmnt', '-J', '-M', str(path), '-o', 'TARGET,SOURCE,FSTYPE,OPTIONS'], capture_output=True, text=True, timeout=10)
    if result.returncode == 1:
        return None
    if result.returncode:
        raise RuntimeError(result.stderr)
    return json.loads(result.stdout)['filesystems'][0]


def mount_volume(args, state):
    _, volume, target = paths(args, state)
    execute(['mount', '-o', 'nodev,nosuid,noexec', '/dev/mapper/' + state['dm'], str(volume)])
    execute(['mount', '--bind', str(volume / 'payload'), str(target)])


def proof(args, state):
    _, volume, target = paths(args, state)
    mounts = [mounted(volume), mounted(target)]
    device = os.stat(volume).st_dev
    if any(not v or v['fstype'] != 'ext4' for v in mounts) or os.stat(target).st_dev != device or device == os.stat(args.run).st_dev:
        raise ValueError('private ext4 mount proof failed')
    return {'mounts': mounts, 'device_id': device, 'namespace': os.readlink('/proc/self/ns/mnt'), 'available_bytes': shutil.disk_usage(volume).free}


def namespace(args, state):
    pid = state['pid']
    if os.readlink(f'/proc/{pid}/ns/mnt') != state['namespace'] or Path(f'/proc/{pid}/stat').read_text().split()[21] != state['start_ticks']:
        raise ValueError('namespace holder identity changed')
    if state['namespace'] == os.readlink('/proc/1/ns/mnt'):
        raise ValueError('refusing the guest host mount namespace')
    return ['nsenter', f'--mount=/proc/{pid}/ns/mnt']


def preflight(args):
    missing = [v for v in ['unshare', 'nsenter', 'setpriv', 'mkfs.ext4', 'e2fsck', 'losetup', 'dmsetup', 'mount', 'umount', 'findmnt', 'systemd-run', 'sync'] if shutil.which(v) is None]
    if missing or shutil.disk_usage(args.run).free < 512 * 1024 * 1024:
        raise ValueError(f'missing tools or 512 MiB headroom: {missing}')
    targets = execute(['dmsetup', 'targets'])
    if not all(re.search(rf'^{v}\s', targets, re.M) for v in ['linear', 'error']):
        raise ValueError('linear/error device-mapper targets unavailable')
    execute(['unshare', '--mount', '--propagation', 'private', 'true'])
    return {'ready': True, 'image_bytes': IMAGE_BYTES, 'dm_targets': targets}


def start(args):
    require_stopped()
    preflight(args)
    if (args.run / 'storage-state.json').exists():
        raise ValueError('this run already owns a volume')
    token = args.run.name[4:]
    state = {'run': str(args.run), 'area': args.area, 'image_bytes': IMAGE_BYTES, 'unit': f'klog-volume-{token}-{args.node}', 'dm': f'klog-{token}-{args.node}', 'dm_uuid': f'KLOG-{token}-{args.node}', 'loop': None, 'mapped': False, 'ready': False, 'cleaned': False, 'created_unix_seconds': int(time.time())}
    image, volume, target = paths(args, state)
    if not target.is_dir() or target.resolve() != target or any(p.is_symlink() for p in target.rglob('*')):
        raise ValueError('source must be a stopped regular storage directory')
    image.parent.mkdir(mode=0o700)
    volume.mkdir()
    with image.open('xb') as file:
        os.posix_fallocate(file.fileno(), 0, IMAGE_BYTES)
    write_state(args, state)
    command = ['systemd-run', '--quiet', '--collect', '--unit=' + state['unit'], '--property=RuntimeMaxSec=600', '--property=TimeoutStopSec=45', '--property=KillMode=process', 'unshare', '--mount', '--propagation', 'private', 'python3', str(Path(__file__).resolve()), 'hold', *identity_args(args)]
    execute(command)
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        state = read_state(args)
        if state.get('error'):
            raise RuntimeError(state['error'])
        if state['ready']:
            namespace(args, state)
            return state
        time.sleep(0.1)
    raise RuntimeError('isolated storage worker did not become ready')


def identity_args(args):
    return ['--run', str(args.run), '--node', str(args.node), '--vmid', str(args.vmid), '--data-uuid', args.data_uuid]


def detach(args, state):
    image, volume, target = paths(args, state)
    validate_image(image)
    associated = json.loads(execute(['losetup', '-J', '-j', str(image), '-O', 'NAME,BACK-FILE']))['loopdevices']
    if len(associated) > 1 or (associated and associated[0]['back-file'] != str(image)):
        raise ValueError('ambiguous image ownership')
    if associated:
        if state['loop'] not in [None, associated[0]['name']]:
            raise ValueError('recorded loop changed')
        state['loop'] = associated[0]['name']
    else:
        state['loop'] = None
    identity = execute(['dmsetup', 'info', '-c', '--noheadings', '-o', 'uuid', state['dm']], accepted=(0, 1))
    if identity and identity != state['dm_uuid']:
        raise ValueError('refusing cleanup of a foreign mapping')
    state['mapped'] = bool(identity)
    write_state(args, state)
    if state['mapped']:
        validate_devices(args, state)
        if state.get('fault') == 'eio':
            switch(args, state, False)
        if mounted(target):
            execute(['umount', str(target)])
        if mounted(volume):
            execute(['umount', str(volume)])
        execute(['dmsetup', 'remove', state['dm']])
        state['mapped'] = False
        write_state(args, state)
    if state['loop']:
        validate_image(image)
        rows = json.loads(execute(['losetup', '-J', '-l', '-O', 'NAME,BACK-FILE', state['loop']]))['loopdevices']
        if len(rows) != 1 or rows[0]['back-file'] != str(image):
            raise ValueError('refusing to detach foreign loop')
        execute(['losetup', '--detach', state['loop']])
        state['loop'] = None
    if execute(['losetup', '--associated', str(image)]):
        raise RuntimeError('image still has a loop association')
    state.update(ready=False, cleaned=True)
    write_state(args, state)
    return state


def hold(args):
    state = read_state(args)
    if state.get('pid') is not None or state['cleaned'] or state['mapped'] or state['loop']:
        raise ValueError('refusing to recreate or format an existing storage worker')
    stop = False
    def terminate(_signum, _frame):
        nonlocal stop
        stop = True
    signal.signal(signal.SIGTERM, terminate)
    signal.signal(signal.SIGINT, terminate)
    try:
        state.update(pid=os.getpid(), namespace=os.readlink('/proc/self/ns/mnt'), start_ticks=Path('/proc/self/stat').read_text().split()[21])
        if state['namespace'] == os.readlink('/proc/1/ns/mnt'):
            raise ValueError('worker is not in a private mount namespace')
        write_state(args, state)
        image, volume, target = paths(args, state)
        validate_image(image)
        execute(['mkfs.ext4', '-q', '-F', '-m', '0', '-E', 'lazy_itable_init=0,lazy_journal_init=0', str(image)], timeout=30)
        state['loop'] = execute(['losetup', '--find', '--show', str(image)])
        write_state(args, state)
        execute(['dmsetup', 'create', state['dm'], '--uuid', state['dm_uuid'], '--table', mapping(state)])
        state['mapped'] = True
        write_state(args, state)
        execute(['mount', '-o', 'nodev,nosuid,noexec', '/dev/mapper/' + state['dm'], str(volume)])
        shutil.copytree(target, volume / 'payload')
        owner = pwd.getpwnam('bucky')
        for path in [volume / 'payload', *(volume / 'payload').rglob('*')]:
            os.chown(path, owner.pw_uid, owner.pw_gid)
        with (volume / 'probe').open('xb') as file:
            file.write(b'\0' * 8192)
            file.flush()
            os.fsync(file.fileno())
        execute(['sync', '-f', str(volume)])
        execute(['mount', '--bind', str(volume / 'payload'), str(target)])
        state.update(ready=True, proof=proof(args, state))
        write_state(args, state)
        while not stop:
            time.sleep(0.2)
    except Exception as error:
        state = read_state(args)
        state['error'] = str(error)
        write_state(args, state)
    finally:
        state = read_state(args)
        try:
            validate(args)
            execute(['systemctl', 'stop', 'klog-lab.service'])
            require_stopped()
            with locked(args):
                state = detach(args, read_state(args))
        except Exception as error:
            state['cleanup_error'] = str(error)
            write_state(args, state)
    return state


def locked(args):
    file = (args.run / 'storage.lock').open('a')
    deadline = time.monotonic() + 15
    while True:
        try:
            fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return file
        except BlockingIOError:
            if time.monotonic() > deadline:
                file.close()
                raise TimeoutError('owned storage operation is still running')
            time.sleep(0.05)


def inside(args):
    with locked(args):
        state = read_state(args)
        namespace(args, state)
        if os.readlink('/proc/self/ns/mnt') != state['namespace']:
            raise ValueError('operation is outside the owned mount namespace')
        validate_devices(args, state)
        image, volume, target = paths(args, state)
        if args.action == 'inject':
            proof(args, state)
            if state.get('fault'):
                raise ValueError('fault already active')
            state['fault'] = args.fault
            write_state(args, state)
            observed = None
            written = 0
            if args.fault == 'readonly':
                execute(['mount', '-o', 'remount,ro', str(volume)])
                try:
                    with (volume / 'readonly-probe').open('xb'):
                        pass
                except OSError as error:
                    observed = error.errno
            elif args.fault == 'eio':
                fd = os.open(volume / 'probe', os.O_RDWR | os.O_DIRECT)
                try:
                    switch(args, state, True)
                    with mmap.mmap(-1, 4096) as block:
                        try:
                            os.pwrite(fd, block, 0)
                        except OSError as error:
                            observed = error.errno
                finally:
                    os.close(fd)
            else:
                with (volume / 'filler').open('xb', buffering=0) as file:
                    while written < IMAGE_BYTES:
                        try:
                            count = file.write(b'F' * 65536)
                            written += count
                            os.fsync(file.fileno())
                        except OSError as error:
                            observed = error.errno
                            break
            expected = {'readonly': errno.EROFS, 'eio': errno.EIO, 'enospc': errno.ENOSPC}[args.fault]
            if observed != expected:
                raise RuntimeError(f'fault was not observed: expected errno={expected}, actual={observed}')
            state['injection'] = {'fault': args.fault, 'errno': observed, 'filled_bytes': written, 'dm_table': execute(['dmsetup', 'table', state['dm']]), 'mounts': [mounted(volume), mounted(target)]}
            write_state(args, state)
            return state['injection']
        if args.action == 'repair':
            require_stopped()
            if state.get('fault') == 'eio':
                switch(args, state, False)
                execute(['umount', str(target)])
                execute(['umount', str(volume)])
                state['fsck'] = execute(['e2fsck', '-p', '/dev/mapper/' + state['dm']], timeout=30, accepted=(0, 1))
                mount_volume(args, state)
            elif state.get('fault') == 'readonly':
                execute(['mount', '-o', 'remount,rw', str(volume)])
            elif state.get('fault') == 'enospc':
                (volume / 'filler').unlink()
                execute(['sync', '-f', str(volume)])
            state['fault'] = None
            state['repaired'] = proof(args, state)
            write_state(args, state)
            return state
        return {'state': state, 'proof': proof(args, state)}


def cleanup(args):
    path = args.run / 'storage-state.json'
    if not path.exists():
        return {'cleaned': True, 'created': False}
    state = read_state(args)
    if not state['cleaned']:
        execute(['systemctl', 'stop', 'klog-lab.service'])
        execute(['systemctl', 'stop', state['unit'] + '.service'], timeout=55)
        state = read_state(args)
        if not state['cleaned']:
            require_stopped()
            with locked(args):
                state = detach(args, state)
    state['kernel_events'] = execute(['journalctl', '-k', '--since=@' + str(state['created_unix_seconds']), '-n', '200', '--no-pager', '-o', 'short-iso'])
    write_state(args, state)
    image, _, _ = paths(args, state)
    if execute(['losetup', '--associated', str(image)]):
        raise RuntimeError('loop survived cleanup')
    return state


def validate(args):
    if os.geteuid() != 0:
        raise ValueError('only the isolated storage controller requires sudo')
    if args.run.resolve() != args.run or not args.run.is_dir():
        raise ValueError('run must be its canonical owned directory')
    validate_owner(args.run, args.node, args.vmid, args.data_uuid, json.loads(Path('/etc/klog-lab.json').read_text()), Path('/var/lib/klog-lab/active-run/owner').read_text())
    if execute(['findmnt', '-n', '-o', 'UUID', '-T', '/var/lib/klog-lab']) != args.data_uuid:
        raise ValueError('dedicated data volume changed')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('action', choices=['preflight', 'start', 'hold', 'inject', 'repair', 'status', 'cleanup'])
    parser.add_argument('--run', type=Path, required=True)
    parser.add_argument('--node', type=int, required=True)
    parser.add_argument('--vmid', type=int, required=True)
    parser.add_argument('--data-uuid', required=True)
    parser.add_argument('--area', choices=AREAS, default='raft')
    parser.add_argument('--fault', choices=['readonly', 'eio', 'enospc'], default='readonly')
    parser.add_argument('--inside', action='store_true')
    args = parser.parse_args()
    os.umask(0o077)
    validate(args)
    if args.action in ['preflight', 'start', 'hold', 'cleanup']:
        result = {'preflight': preflight, 'start': start, 'hold': hold, 'cleanup': cleanup}[args.action](args)
    elif args.inside:
        result = inside(args)
    else:
        state = read_state(args)
        command = [*namespace(args, state), 'python3', str(Path(__file__).resolve()), args.action, *identity_args(args), '--fault', args.fault, '--inside']
        result = json.loads(execute(command, timeout=35))
    print(json.dumps(result), flush=True)


if __name__ == '__main__':
    main()
