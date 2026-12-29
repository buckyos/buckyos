import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
try:
    import vm_snapshot_interrupt as interrupt
finally:
    sys.path.pop(0)


class SnapshotInterruptTests(unittest.TestCase):
    def fixture(self, root):
        state = root / 'data/state_store.rocks'
        active = 'gen-' + str(uuid.uuid4())
        (state / 'generations' / active).mkdir(parents=True)
        (state / 'CURRENT_STATE').write_text('KLOG_STATE_LAYOUT_1\n' + active)
        return state, active

    def test_candidates_reject_symlinks_and_invalid_pointer(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            state, active = self.fixture(root)
            self.assertEqual(interrupt.candidates(state, active), [])
            (state / 'generations/link').symlink_to(state / 'generations' / active)
            with self.assertRaisesRegex(ValueError, 'invalid generation'):
                interrupt.candidates(state, active)
            (state / 'CURRENT_STATE').write_text('KLOG_STATE_LAYOUT_1\ngen-invalid')
            with self.assertRaises(ValueError):
                interrupt.pointer(state)

    def run_capture(self, mode):
        with tempfile.TemporaryDirectory() as tmp, subprocess.Popen(['sleep', '30']) as child:
            root = Path(tmp)
            state, active = self.fixture(root)
            candidate = state / 'generations' / ('gen-' + str(uuid.uuid4()))
            args = SimpleNamespace(run=root, cycle=1)
            tick = (Path('/proc') / str(child.pid) / 'stat').read_text().split()[21]
            def check(run, pid, ticks):
                self.assertEqual((run, pid, ticks), (root, child.pid, tick))
                return (Path('/proc') / str(pid) / 'stat').read_text().split()[2]
            errors = []
            def controller():
                try:
                    deadline = time.monotonic() + 5
                    report = root / 'interrupt-1.json'
                    while not report.exists():
                        if time.monotonic() > deadline: raise TimeoutError('not armed')
                        time.sleep(0.005)
                    candidate.mkdir()
                    (candidate / 'CURRENT').write_text('MANIFEST')
                    while json.loads(report.read_text())['status'] == 'armed':
                        if time.monotonic() > deadline: raise TimeoutError('not captured')
                        time.sleep(0.005)
                    if mode != 'race':
                        self.assertEqual(json.loads(report.read_text())['status'], 'stopped')
                        self.assertIn(check(root, child.pid, tick), ['T', 't'])
                        self.assertIsNone(child.poll())
                        (root / 'interrupt-1.command').write_text(mode)
                except BaseException as e:
                    errors.append(e)
            original_kill = os.kill
            def kill(pid, sig):
                original_kill(pid, sig)
                if mode == 'race' and sig == signal.SIGSTOP:
                    (state / 'CURRENT_STATE').write_text('KLOG_STATE_LAYOUT_1\n' + candidate.name)
            thread = threading.Thread(target=controller, daemon=True)
            try:
                with patch.object(interrupt, 'owner_matches', return_value=True), patch.object(interrupt, 'validate'), patch.object(interrupt, 'check_process', side_effect=check), patch.object(interrupt.subprocess, 'check_output', return_value=str(child.pid)), patch.object(interrupt, 'directory_bytes', return_value={'inactive_generation_bytes': 8}), patch.object(interrupt.os, 'kill', side_effect=kill):
                    thread.start()
                    if mode == 'kill':
                        result = interrupt.watch(args)
                        self.assertEqual(result['status'], 'killed')
                        self.assertEqual(result['pointer_before'], result['pointer_stopped'])
                        self.assertEqual(child.wait(timeout=2), -signal.SIGKILL)
                    else:
                        with self.assertRaisesRegex(RuntimeError, 'missed prepublication' if mode == 'race' else 'cancelled'):
                            interrupt.watch(args)
                        self.assertIsNone(child.poll())
                        deadline = time.monotonic() + 2
                        while check(root, child.pid, tick) in ['T', 't'] and time.monotonic() < deadline: time.sleep(0.005)
                        self.assertNotIn(check(root, child.pid, tick), ['T', 't'])
                thread.join(timeout=6)
                self.assertFalse(thread.is_alive())
                if errors: raise errors[0]
            finally:
                if child.poll() is None:
                    original_kill(child.pid, signal.SIGCONT)
                    child.kill()
                    child.wait(timeout=2)

    def test_kill_requires_real_candidate_capture_and_stopped_process(self):
        self.run_capture('kill')

    def test_missed_window_is_failed_and_process_resumes(self):
        self.run_capture('race')

    def test_controller_cancellation_resumes_stopped_process(self):
        self.run_capture('cancel')

    def test_missing_candidate_times_out_without_signalling(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.fixture(root)
            args = SimpleNamespace(run=root, cycle=1)
            with patch.object(interrupt, 'check_process'), patch.object(interrupt.subprocess, 'check_output', return_value=str(os.getpid())), patch.object(interrupt.time, 'monotonic', side_effect=[0, 121]), patch.object(interrupt.os, 'kill') as kill:
                with self.assertRaisesRegex(TimeoutError, 'not observed'):
                    interrupt.watch(args)
                kill.assert_not_called()
            self.assertEqual(json.loads((root / 'interrupt-1.json').read_text())['status'], 'failed')

    def test_cleanup_refuses_to_complete_while_observer_is_still_active(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            report = root / 'interrupt-1.json'
            report.write_text(json.dumps({'status':'stopped','cycle':1,'pid':123,'start_ticks':'456'}))
            with patch.object(interrupt, 'resume') as resume, patch.object(interrupt.time, 'monotonic', side_effect=[0, 4]):
                with self.assertRaisesRegex(RuntimeError, 'retain owner'):
                    interrupt.cleanup(SimpleNamespace(run=root))
                resume.assert_called_once_with(root, 123, '456')
            self.assertEqual((root / 'interrupt-1.command').read_text(), 'cancel')
            self.assertEqual(json.loads(report.read_text())['status'], 'stopped')

    def test_completed_kill_cleanup_does_not_signal_a_restarted_pid(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / 'interrupt-1.json').write_text(json.dumps({'status':'killed','cycle':1,'pid':123,'start_ticks':'456'}))
            with patch.object(interrupt, 'resume') as resume:
                result = interrupt.cleanup(SimpleNamespace(run=root))
                resume.assert_not_called()
            self.assertEqual(result['interruptions'][0]['status'], 'killed')
            self.assertFalse((root / 'interrupt-1.command').exists())

    def test_pid_reuse_and_wrong_executable_fail_closed(self):
        with self.assertRaisesRegex(ValueError, 'lifetime'):
            interrupt.check_process(Path('/tmp/unused'), os.getpid(), 'wrong')
        ticks = (Path('/proc') / str(os.getpid()) / 'stat').read_text().split()[21]
        with self.assertRaisesRegex(ValueError, 'executable'):
            interrupt.check_process(Path('/tmp/unused'), os.getpid(), ticks)


if __name__ == '__main__':
    unittest.main()
