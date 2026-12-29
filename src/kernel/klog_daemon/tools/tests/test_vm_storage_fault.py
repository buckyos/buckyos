import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
try:
    import vm_storage_fault as storage
finally:
    sys.path.pop(0)


class VmStorageFaultTests(unittest.TestCase):
    def args_state(self, root):
        run = root / ('run-' + 'a' * 32)
        run.mkdir()
        args = SimpleNamespace(run=run, node=1, vmid=104, data_uuid='disk')
        state = {'run': str(run), 'area': 'raft', 'image_bytes': storage.IMAGE_BYTES, 'unit': 'klog-volume-' + 'a' * 32 + '-1', 'dm': 'klog-' + 'a' * 32 + '-1', 'dm_uuid': 'KLOG-' + 'a' * 32 + '-1', 'loop': '/dev/loop5', 'mapped': True, 'cleaned': False, 'fault': None}
        image, _, _ = storage.paths(args, state)
        image.parent.mkdir()
        with image.open('wb') as file:
            file.truncate(storage.IMAGE_BYTES)
        storage.write_state(args, state)
        return args, state, image

    def test_arbitrary_size_device_and_symlink_are_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            image = root / 'image'
            image.write_bytes(b'not a bounded image')
            for path in [root, image, root / 'absent']:
                with self.subTest(path=path), self.assertRaises(ValueError):
                    storage.validate_image(path)
            with image.open('wb') as file:
                file.truncate(storage.IMAGE_BYTES)
            storage.validate_image(image)
            link = root / 'link'
            link.symlink_to(image)
            with self.assertRaises(ValueError):
                storage.validate_image(link)

    def test_state_cannot_redirect_to_other_units_devices_or_targets(self):
        with tempfile.TemporaryDirectory() as tmp:
            args, state, _ = self.args_state(Path(tmp))
            self.assertEqual(storage.read_state(args), state)
            for field, value in [('unit', 'buckyos.service'), ('dm', 'root-volume'), ('dm_uuid', 'foreign'), ('run', '/'), ('area', '../../root'), ('image_bytes', 1)]:
                with self.subTest(field=field):
                    storage.write_state(args, dict(state, **{field: value}))
                    with self.assertRaises(ValueError):
                        storage.read_state(args)

    def test_foreign_loop_backing_or_dm_uuid_stops_before_mutation(self):
        with tempfile.TemporaryDirectory() as tmp:
            args, state, image = self.args_state(Path(tmp))
            for backing, identity in [('/another/image', state['dm_uuid']), (str(image), 'foreign')]:
                rows = json.dumps({'loopdevices': [{'name': '/dev/loop5', 'back-file': backing}]})
                with patch.object(storage, 'execute', side_effect=[rows, identity]) as execute:
                    with self.assertRaises(ValueError):
                        storage.switch(args, state, True)
                    self.assertTrue(all('suspend' not in c.args[0] and 'remove' not in c.args[0] for c in execute.call_args_list))

    def test_switch_resumes_device_if_reload_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            args, state, _ = self.args_state(Path(tmp))
            def execute(command):
                if 'reload' in command:
                    raise RuntimeError('injected reload failure')
                return ''
            with patch.object(storage, 'validate_devices'), patch.object(storage, 'execute', side_effect=execute) as commands:
                with self.assertRaisesRegex(RuntimeError, 'reload failure'):
                    storage.switch(args, state, True)
            self.assertEqual(commands.call_args_list[-1].args[0], ['dmsetup', 'resume', state['dm']])

    def test_holder_pid_reuse_or_host_namespace_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            args, state, _ = self.args_state(Path(tmp))
            state.update(pid=os.getpid(), namespace=os.readlink('/proc/self/ns/mnt'), start_ticks='wrong')
            with self.assertRaises(ValueError):
                storage.namespace(args, state)
            state['start_ticks'] = Path('/proc/self/stat').read_text().split()[21]
            with patch.object(storage.os, 'readlink', return_value=state['namespace']), self.assertRaisesRegex(ValueError, 'host mount namespace'):
                storage.namespace(args, state)

    def test_failed_dm_remove_keeps_state_and_loop_for_retry(self):
        with tempfile.TemporaryDirectory() as tmp:
            args, state, image = self.args_state(Path(tmp))
            def execute(command, **kwargs):
                if command[0] == 'losetup' and '-J' in command:
                    return json.dumps({'loopdevices': [{'name': '/dev/loop5', 'back-file': str(image)}]})
                if command[:2] == ['dmsetup', 'info']:
                    return state['dm_uuid']
                if command[:2] == ['dmsetup', 'remove']:
                    raise RuntimeError('device busy')
                raise AssertionError(command)
            with patch.object(storage, 'execute', side_effect=execute) as commands, patch.object(storage, 'validate_devices'), patch.object(storage, 'mounted', return_value=None):
                with self.assertRaisesRegex(RuntimeError, 'device busy'):
                    storage.detach(args, state)
            saved = storage.read_state(args)
            self.assertFalse(saved['cleaned'])
            self.assertTrue(saved['mapped'])
            self.assertEqual(saved['loop'], '/dev/loop5')
            self.assertFalse(any('--detach' in c.args[0] for c in commands.call_args_list))

    def test_cleanup_recovers_mapping_created_before_state_was_saved(self):
        with tempfile.TemporaryDirectory() as tmp:
            args, state, image = self.args_state(Path(tmp))
            state.update(loop=None, mapped=False)
            def execute(command, **kwargs):
                if command[0] == 'losetup' and '-J' in command:
                    return json.dumps({'loopdevices': [{'name': '/dev/loop5', 'back-file': str(image)}]})
                if command[:2] == ['dmsetup', 'info']:
                    return state['dm_uuid']
                return ''
            with patch.object(storage, 'execute', side_effect=execute) as commands, patch.object(storage, 'validate_devices'), patch.object(storage, 'mounted', return_value=None):
                result = storage.detach(args, state)
            self.assertTrue(result['cleaned'])
            self.assertIsNone(result['loop'])
            self.assertIn(['dmsetup', 'remove', state['dm']], [c.args[0] for c in commands.call_args_list])
            self.assertIn(['losetup', '--detach', '/dev/loop5'], [c.args[0] for c in commands.call_args_list])
            self.assertTrue(image.exists())

    def test_foreign_mapping_cannot_be_removed_even_with_missing_saved_state(self):
        with tempfile.TemporaryDirectory() as tmp:
            args, state, image = self.args_state(Path(tmp))
            state['mapped'] = False
            with patch.object(storage, 'execute', side_effect=[json.dumps({'loopdevices': [{'name': '/dev/loop5', 'back-file': str(image)}]}), 'foreign-uuid']) as execute:
                with self.assertRaises(ValueError):
                    storage.detach(args, state)
            self.assertFalse(any('remove' in c.args[0] for c in execute.call_args_list))

    def test_worker_cannot_reformat_a_retained_image(self):
        with tempfile.TemporaryDirectory() as tmp:
            args, state, image = self.args_state(Path(tmp))
            for changes in [{'pid': 123}, {'cleaned': True}, {'mapped': True}, {'loop': '/dev/loop5'}]:
                state.update(mapped=False, loop=None, cleaned=False)
                state.pop('pid', None)
                state.update(changes)
                storage.write_state(args, state)
                with patch.object(storage, 'execute') as execute:
                    with self.assertRaisesRegex(ValueError, 'recreate or format'):
                        storage.hold(args)
                    execute.assert_not_called()
            self.assertTrue(image.exists())

    def test_live_daemon_prevents_volume_creation(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = SimpleNamespace(run=Path(tmp))
            with patch.object(storage, 'active', return_value='active'), patch.object(storage, 'execute') as execute:
                with self.assertRaises(ValueError):
                    storage.start(args)
                execute.assert_not_called()
            self.assertFalse((args.run / 'storage-state.json').exists())


if __name__ == '__main__':
    unittest.main()
