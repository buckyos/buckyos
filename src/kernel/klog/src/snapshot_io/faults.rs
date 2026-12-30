use super::*;
use std::pin::Pin;
use std::task::{Context, Poll};

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct IoFault {
    stage: String,
    after: u64,
    errno: i32,
    pub completed: u64,
    pub hit: bool,
    pub reserved: u64,
}

impl SnapshotResources {
    pub(crate) fn fail_io(&self, stage: &str, after: u64, errno: i32) {
        assert!(matches!(errno, 5 | 28));
        let mut fault = self.fault.lock().unwrap();
        assert!(fault.as_ref().is_none_or(|f| f.hit));
        *fault = Some(IoFault {
            stage: stage.into(),
            after,
            errno,
            completed: 0,
            hit: false,
            reserved: 0,
        });
    }
    pub(crate) fn io_fault(&self) -> IoFault {
        self.fault.lock().unwrap().clone().expect("missing fault")
    }
    pub(super) fn permit_io(&self, stage: &str, requested: usize) -> io::Result<usize> {
        let requested = self.gate_io(stage, requested)?;
        let mut fault = self.fault.lock().unwrap();
        let Some(f) = fault.as_mut().filter(|f| f.stage == stage && !f.hit) else {
            return Ok(requested);
        };
        if f.completed >= f.after {
            f.hit = true;
            f.reserved = self.used();
            assert!(
                f.reserved > 0,
                "IO injection must follow a successful reservation"
            );
            return Err(io::Error::from_raw_os_error(f.errno));
        }
        Ok(requested.min((f.after - f.completed) as usize))
    }
    pub(super) fn completed_io(&self, stage: &str, amount: usize) {
        if let Some(gate) = self
            .gate
            .lock()
            .unwrap()
            .as_mut()
            .filter(|g| g.state.stage == stage && !g.state.hit)
        {
            gate.state.completed += amount as u64;
        }
        if let Some(f) = self
            .fault
            .lock()
            .unwrap()
            .as_mut()
            .filter(|f| f.stage == stage && !f.hit)
        {
            f.completed += amount as u64;
        }
    }
    pub(crate) fn sync_io(&self, stage: &str, completed: u64) -> io::Result<()> {
        self.completed_io(stage, completed as usize);
        self.permit_io(stage, 0).map(|_| ())
    }
    pub(crate) fn fault_writer<'a, W>(
        &'a self,
        writer: W,
        stage: &'static str,
    ) -> FaultWriter<'a, W> {
        FaultWriter {
            writer,
            resources: self,
            stage,
        }
    }
}

pub(crate) struct FaultWriter<'a, W> {
    writer: W,
    resources: &'a SnapshotResources,
    stage: &'static str,
}
impl<W: Write> Write for FaultWriter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let allowed = self.resources.permit_io(self.stage, bytes.len())?;
        let written = self.writer.write(&bytes[..allowed])?;
        self.resources.completed_io(self.stage, written);
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}
impl<W: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for FaultWriter<'_, W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let allowed = self.resources.permit_io(self.stage, bytes.len())?;
        let result = Pin::new(&mut self.writer).poll_write(cx, &bytes[..allowed]);
        if let Poll::Ready(Ok(written)) = result {
            self.resources.completed_io(self.stage, written);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.writer).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.writer).poll_shutdown(cx)
    }
}

impl SnapshotPath {
    pub(crate) fn test_resources(&self) -> Arc<SnapshotResources> {
        self.reservation
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .resources
            .clone()
    }
}

pub(crate) struct IoGate {
    state: IoFault,
    action: Option<Box<dyn FnOnce(IoFault) -> io::Result<()> + Send>>,
}
impl std::fmt::Debug for IoGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.state.fmt(f)
    }
}
impl SnapshotResources {
    pub(crate) fn gate_after_io(
        &self,
        stage: &str,
        after: u64,
        action: impl FnOnce(IoFault) -> io::Result<()> + Send + 'static,
    ) {
        let mut gate = self.gate.lock().unwrap();
        assert!(gate.as_ref().is_none_or(|g| g.state.hit));
        *gate = Some(IoGate {
            state: IoFault {
                stage: stage.into(),
                after,
                errno: 0,
                completed: 0,
                hit: false,
                reserved: 0,
            },
            action: Some(Box::new(action)),
        });
    }
    pub(crate) fn io_gate(&self) -> IoFault {
        self.gate
            .lock()
            .unwrap()
            .as_ref()
            .expect("missing IO gate")
            .state
            .clone()
    }
    fn gate_io(&self, stage: &str, requested: usize) -> io::Result<usize> {
        let mut guard = self.gate.lock().unwrap();
        let Some(gate) = guard
            .as_mut()
            .filter(|g| g.state.stage == stage && !g.state.hit)
        else {
            return Ok(requested);
        };
        if gate.state.completed < gate.state.after {
            return Ok(requested.min((gate.state.after - gate.state.completed) as usize));
        }
        gate.state.hit = true;
        gate.state.reserved = self.used();
        assert!(
            gate.state.reserved > 0,
            "device gate must follow reservation"
        );
        let state = gate.state.clone();
        let action = gate.action.take().unwrap();
        drop(guard);
        action(state)?;
        Ok(requested)
    }
}
