use crate::protocol::aicc_krpc::{aicc_krpc_adapter, aicc_krpc_artifact_download};
use crate::protocol::{
    CodecRegistry, ProtocolAdapterPlugin, ProtocolResultValue, AICC_KRPC_ADAPTER_ID,
};

pub(super) struct Plugin;

impl ProtocolAdapterPlugin for Plugin {
    fn register(&self, registry: &mut CodecRegistry) -> ProtocolResultValue<()> {
        let (descriptor, codecs) = aicc_krpc_adapter();
        registry.register_codecs(descriptor, codecs)?;
        registry.register_artifact_download(AICC_KRPC_ADAPTER_ID, aicc_krpc_artifact_download())
    }
}
