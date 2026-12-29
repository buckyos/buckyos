import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
try:
    import vm_network_fault as fault
finally:
    sys.path.pop(0)


class VmNetworkFaultTests(unittest.TestCase):
    def test_identity_owner_and_run_path_are_required(self):
        run = Path('/var/lib/klog-lab/runs/run-' + 'a' * 32)
        marker = {'vmid': 104, 'data_uuid': 'test-disk', 'name': 'klog-lab-1'}
        fault.validate_owner(run, 1, 104, 'test-disk', marker, str(run))
        for args in [(Path('/var/lib/klog-lab'), 1, 104, 'test-disk', marker, str(run)),
                     (run, 2, 104, 'test-disk', marker, str(run)),
                     (run, 1, 100, 'test-disk', marker, str(run)),
                     (run, 1, 104, 'wrong-disk', marker, str(run)),
                     (run, 1, 104, 'test-disk', marker, str(run) + 'b')]:
            with self.subTest(args=args), self.assertRaises(ValueError):
                fault.validate_owner(*args)

    def test_only_other_dedicated_nodes_are_valid_targets(self):
        fault.validate_targets(1, [2, 3])
        for peers in [[], [1], [2, 2], [4], [0]]:
            with self.subTest(peers=peers), self.assertRaises(ValueError):
                fault.validate_targets(1, peers)

    def test_profiles_only_filter_selected_raft_loopback_connections(self):
        for profile in fault.PROFILES:
            plan = fault.commands(profile, [2, 3])
            for command in plan:
                self.assertEqual(command[command.index('dev') + 1], 'lo')
            self.assertEqual(plan[0][-16:], ['2'] * 16)
            filters = plan[2:]
            self.assertEqual(len(filters), 2 if profile == 'blackhole' else 4)
            for command in filters:
                self.assertEqual(command[command.index('ip_proto') + 1], 'tcp')
                for field in ['src_ip', 'dst_ip']:
                    self.assertEqual(command[command.index(field) + 1], '127.0.0.1/32')
                direction = 'dst_port' if 'dst_port' in command else 'src_port'
                self.assertIn(command[command.index(direction) + 1], ['41002', '41003'])
                if profile == 'blackhole':
                    self.assertEqual(direction, 'dst_port')
        with self.assertRaises(ValueError):
            fault.commands('unknown', [2])

    def args(self, run):
        return SimpleNamespace(run=run, node=1, vmid=104, data_uuid='test-disk', peers=[2], profile='delay', watchdog=False)

    def original(self):
        return [{'kind': 'noqueue', 'handle': '0:', 'root': True}]

    def state(self, args):
        return {'run': str(args.run), 'profile': args.profile, 'timer': f'klog-netem-{args.run.name[4:]}-{args.profile}'}

    def test_existing_qdisc_or_owned_fault_is_never_replaced(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = self.args(Path(tmp))
            with patch.object(fault, 'qdiscs', return_value=[{'root': True, 'kind': 'fq_codel', 'handle': '42:'}]), patch.object(fault, 'execute') as execute:
                with self.assertRaises(ValueError):
                    fault.apply(args)
                execute.assert_not_called()
            (args.run / 'netem-state.json').write_text('{}')
            with patch.object(fault, 'execute') as execute, self.assertRaises(ValueError):
                fault.apply(args)
            execute.assert_not_called()

    def test_watchdog_is_armed_before_fault_and_partial_failure_is_cleaned(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = self.args(Path(tmp))
            calls = []
            def execute(command):
                calls.append(command)
                self.assertTrue((args.run / 'netem-state.json').exists())
                if command[:3] == ['tc', 'qdisc', 'add']:
                    raise RuntimeError('injected tc error')
                return ''
            with patch.object(fault, 'qdiscs', return_value=self.original()), patch.object(fault, 'execute', side_effect=execute), patch.object(fault, 'clear') as clear:
                with self.assertRaisesRegex(RuntimeError, 'injected tc error'):
                    fault.apply(args)
                clear.assert_called_once_with(args)
            self.assertEqual(calls[0][0], 'systemd-run')
            self.assertIn('--on-active=120', calls[0])
            self.assertIn('--watchdog', calls[0])
            self.assertEqual(calls[1][0], 'tc')

    def test_foreign_qdisc_or_state_cannot_be_removed(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = self.args(Path(tmp))
            state = args.run / 'netem-state.json'
            state.write_text(json.dumps(self.state(args)))
            with patch.object(fault, 'qdiscs', return_value=[{'root': True, 'kind': 'prio', 'handle': '42:'}]), patch.object(fault, 'execute') as execute:
                with self.assertRaises(ValueError):
                    fault.clear(args)
                execute.assert_not_called()
            state.write_text(json.dumps(dict(self.state(args), run='another-run')))
            with patch.object(fault, 'qdiscs', return_value=self.original()), patch.object(fault, 'execute') as execute:
                with self.assertRaises(ValueError):
                    fault.clear(args)
                execute.assert_not_called()
            self.assertTrue(state.exists())

    def test_watchdog_restores_owned_rule_and_retains_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = self.args(Path(tmp))
            args.watchdog = True
            state = args.run / 'netem-state.json'
            state.write_text(json.dumps(self.state(args)))
            active = [{'root': True, 'kind': 'prio', 'handle': fault.ROOT_HANDLE}, {'kind': 'netem', 'handle': fault.NETEM_HANDLE, 'drops': 12}]
            with patch.object(fault, 'qdiscs', side_effect=[active, active, self.original()]), patch.object(fault, 'uplink', return_value={'eth0': []}), patch.object(fault, 'execute', return_value='[]') as execute, patch.object(fault.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0, '', '')):
                result = fault.clear(args)
            self.assertTrue(result['restored'])
            self.assertEqual(result['restored_by'], 'watchdog')
            self.assertEqual(result['before']['qdiscs'][1]['drops'], 12)
            self.assertFalse(state.exists())
            self.assertEqual(json.loads((args.run / 'netem-last.json').read_text()), result)
            self.assertIn(['tc', 'qdisc', 'del', 'dev', 'lo', 'root', 'handle', fault.ROOT_HANDLE], [call.args[0] for call in execute.call_args_list])

    def test_failed_restore_keeps_owner_state_for_retry(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = self.args(Path(tmp))
            state = args.run / 'netem-state.json'
            state.write_text(json.dumps(self.state(args)))
            active = [{'root': True, 'kind': 'prio', 'handle': fault.ROOT_HANDLE}]
            with patch.object(fault, 'qdiscs', return_value=active), patch.object(fault, 'uplink', return_value={}), patch.object(fault, 'execute', return_value='[]'):
                with self.assertRaisesRegex(RuntimeError, 'noqueue'):
                    fault.clear(args)
            self.assertTrue(state.exists())
            self.assertFalse((args.run / 'netem-last.json').exists())


if __name__ == '__main__':
    unittest.main()
