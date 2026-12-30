import json
import os
import resource
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
try:
    import vm_resource_probe as probe
finally:
    sys.path.pop(0)


class ResourceProbeTests(unittest.TestCase):
    def test_headroom_and_runtime_limits_fail_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            for available, disk in [(1023*probe.MIB, 4*1024*probe.MIB), (2*1024*probe.MIB, 3071*probe.MIB)]:
                with patch.object(probe, 'memory', return_value={'MemAvailable':available}), patch.object(probe.os, 'statvfs', return_value=SimpleNamespace(f_bavail=disk, f_frsize=1)):
                    with self.assertRaisesRegex(ValueError, '20k baseline'):
                        probe.admission(Path(tmp))
        good={'VmRSS':128*probe.MIB,'MemAvailable':1024*probe.MIB,'disk_free_bytes':4096*probe.MIB}
        probe.check_limits(good)
        for key,value in [('VmRSS',1537*probe.MIB),('MemAvailable',255*probe.MIB),('disk_free_bytes',1023*probe.MIB)]:
            with self.assertRaises(ValueError):probe.check_limits(dict(good,**{key:value}))

    def test_larger_scale_has_separate_admission_and_rejects_unknown_scale(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with patch.object(probe, 'memory', return_value={'MemAvailable': 1024 * probe.MIB}), patch.object(probe.os, 'statvfs', return_value=SimpleNamespace(f_bavail=4095 * probe.MIB, f_frsize=1)):
                probe.admission(root, 20000)
                with self.assertRaisesRegex(ValueError, '100k baseline'):
                    probe.admission(root, 100000)
            with patch.object(probe, 'memory', return_value={'MemAvailable': 1024 * probe.MIB}), patch.object(probe.os, 'statvfs', return_value=SimpleNamespace(f_bavail=4096 * probe.MIB, f_frsize=1)):
                report = probe.admission(root, 100000)
                self.assertEqual(report['snapshot_temporary_budget_bytes'], 1024 * probe.MIB)
                self.assertEqual(sum(report[k] for k in ['live_and_wal_allowance_bytes', 'snapshot_temporary_budget_bytes', 'artifacts_allowance_bytes', 'safety_margin_bytes']), report['minimum_disk_bytes'])
            with self.assertRaisesRegex(ValueError, 'unsupported'):
                probe.admission(root, 500001)

    def test_500k_admission_separates_memory_and_complete_space_budget(self):
        for memory, free in [(1279*probe.MIB, 16*1024*probe.MIB), (1280*probe.MIB, 16383*probe.MIB)]:
            with self.assertRaisesRegex(ValueError, '500k baseline'):
                probe.admission_values({'MemAvailable': memory}, free, 500000)
        result = probe.admission_values({'MemAvailable': 1280*probe.MIB}, 16384*probe.MIB, 500000)
        self.assertEqual(result['snapshot_temporary_budget_bytes'], 8*1024*probe.MIB)
        self.assertEqual(sum(result[k] for k in ['snapshot_temporary_budget_bytes','live_and_wal_allowance_bytes','artifacts_allowance_bytes','safety_margin_bytes']), result['minimum_disk_bytes'])

    def test_directory_accounting_distinguishes_generations_scratch_and_hardlinks(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            state=root/'state_store.rocks'
            active=state/'generations/gen-a'
            inactive=state/'generations/gen-b'
            for d in [active,inactive,state/'.snapshot-work',root/'snapshots',root/'raft_log.rocks']:d.mkdir(parents=True)
            pointer=state/'CURRENT_STATE';pointer.write_text('KLOG_STATE_LAYOUT_1\ngen-a')
            (active/'a').write_bytes(b'a'*4096)
            os.link(active/'a',inactive/'a')
            (state/'.snapshot-work/stage').write_bytes(b's'*10)
            (root/'snapshots/snapshot.temp').write_bytes(b'r'*20)
            (root/'snapshots/snapshot_saved').write_bytes(b'p'*30)
            (root/'raft_log.rocks/wal').write_bytes(b'w'*40)
            result=probe.directory_bytes(root)
            self.assertEqual(result['active_generation_bytes'],4096)
            self.assertEqual(result['inactive_generation_bytes'],4096)
            self.assertEqual(result['snapshot_work_bytes'],10)
            self.assertEqual(result['snapshot_staging_bytes'],20)
            self.assertEqual(result['snapshot_files_bytes'],50)
            self.assertEqual(result['raft_bytes'],40)
            files={p.stat().st_ino:p.stat().st_blocks*512 for p in root.rglob('*') if p.is_file()}
            self.assertEqual(result['allocated_bytes'],sum(files.values()))
            (root/'link').symlink_to(active)
            with self.assertRaisesRegex(ValueError,'symlinks'):probe.directory_bytes(root)

    def test_process_records_descriptor_count_and_effective_limits(self):
        ticks = (Path('/proc') / str(os.getpid()) / 'stat').read_text().split()[21]
        report = probe.process(os.getpid(), ticks)
        soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        self.assertGreaterEqual(report['open_fds'], 3)
        self.assertEqual(report['nofile_soft'], soft)
        self.assertEqual(report['nofile_hard'], hard)

    def test_failure_context_preserves_fatal_and_bounds_log_read(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fatal = '04:01:16 [ERROR] klog daemon failed: Raft Fatal: SST: Too many open files'
            (root / 'daemon.log').write_text('unrelated' * 100000 + '\n' + fatal + '\n')
            with patch.object(probe.subprocess, 'check_output', return_value='Result=exit-code\nExecMainStatus=1\nLimitNOFILESoft=1024\nUnrequested=value\n'):
                detail = probe.failure_context(root)
            self.assertEqual(detail['daemon_failure'], fatal)
            self.assertEqual(detail['daemon_errors'], [fatal])
            self.assertEqual(detail['service']['LimitNOFILESoft'], '1024')
            self.assertNotIn('Unrequested', detail['service'])
            self.assertLess(len(json.dumps(detail)), 4096)

    def test_diagnostic_failure_cannot_hide_original_probe_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with patch.object(probe.subprocess, 'check_output', side_effect=OSError('service unavailable')):
                report = probe.monitor(SimpleNamespace(run=root, node=3))
            self.assertEqual(report['status'], 'failed')
            self.assertEqual(report['error'], 'service unavailable')
            self.assertIn('daemon_log_error', report)
            self.assertIn('service_query_error', report)
            self.assertEqual(json.loads((root / 'resources.json').read_text()), report)

    def test_pid_reuse_is_rejected(self):
        with self.assertRaisesRegex(ValueError,'reused'):
            probe.process(os.getpid(),'not-this-process')

    def test_sampling_failure_is_retained_and_cannot_report_completion(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);args=SimpleNamespace(run=root,node=1)
            with patch.object(probe.subprocess,'check_output',return_value=str(os.getpid())), patch.object(probe,'sample',side_effect=RuntimeError('missing RSS')):
                real_read=Path.read_text
                def read(path,*a,**kw):
                    if str(path)=='/var/lib/klog-lab/active-run/owner':return str(root)
                    if path==root/'resource-phase':return 'catchup'
                    return real_read(path,*a,**kw)
                with patch.object(Path,'read_text',read):result=probe.monitor(args)
            self.assertEqual(result['status'],'failed')
            self.assertEqual(result['samples'],0)
            self.assertIn('missing RSS',json.loads((root/'resources.json').read_text())['error'])

    def test_returning_to_verification_does_not_count_soak_time_as_sampling_gap(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = SimpleNamespace(run=root, node=1)
            phases = iter(['verification', 'soak', 'soak', 'verification', 'stop'])
            clock = [0.0]
            real_read = Path.read_text
            def read(path, *args, **kwargs):
                if str(path) == '/var/lib/klog-lab/active-run/owner': return str(root)
                if path == root / 'resource-phase': return next(phases)
                return real_read(path, *args, **kwargs)
            def advance(_seconds): clock[0] += 0.1
            with patch.object(Path, 'read_text', read), patch.object(probe.subprocess, 'check_output', return_value=str(os.getpid())), patch.object(probe, 'sample', return_value={'VmRSS': 1, 'nofile_soft': -1}), patch.object(probe.time, 'monotonic', side_effect=lambda: clock[0]), patch.object(probe.time, 'sleep', side_effect=advance):
                result = probe.monitor(args)
            self.assertEqual(result['status'], 'complete')
            self.assertEqual(result['samples'], 4)
            self.assertEqual(result['phases']['verification']['nofile_soft_peak'], -1)
            self.assertEqual(result['phases']['verification']['samples'], 2)
            self.assertAlmostEqual(result['phases']['verification']['max_gap_ms'], 100)
            self.assertAlmostEqual(result['phases']['soak']['max_gap_ms'], 100)

    def test_sample_cap_and_stop_have_distinct_results(self):
        for phase,limit,status in [('stop',1,'complete'),('baseline',0,'failed')]:
            with self.subTest(phase=phase),tempfile.TemporaryDirectory() as tmp:
                root=Path(tmp);args=SimpleNamespace(run=root,node=1)
                real_read=Path.read_text
                def read(path,*a,**kw):
                    if str(path)=='/var/lib/klog-lab/active-run/owner':return str(root)
                    if path==root/'resource-phase':return phase
                    return real_read(path,*a,**kw)
                with patch.object(probe,'MAX_SECONDS',limit),patch.object(probe.subprocess,'check_output',return_value=str(os.getpid())),patch.object(Path,'read_text',read):result=probe.monitor(args)
                self.assertEqual(result['status'],status)


if __name__=='__main__':unittest.main()
