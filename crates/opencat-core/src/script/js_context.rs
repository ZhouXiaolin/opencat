
use crate::script::recorder::MutationStore;

pub(crate) type GlslReflector = Box<dyn Fn(&str, &str) -> anyhow::Result<serde_json::Value> + Send>;
pub(crate) type AssetReader = Box<dyn Fn(&str) -> anyhow::Result<Vec<u8>> + Send>;
pub(crate) type ImageDecoder = Box<dyn Fn(&[u8]) -> anyhow::Result<(u32, u32, Vec<u8>)> + Send>;
pub(crate) type VideoFrameDecoder =
    Box<dyn Fn(&str, f64) -> anyhow::Result<(Vec<u8>, u32, u32)> + Send>;

pub trait JsContext: Sized {
    fn new() -> anyhow::Result<Self>;

    fn eval(&self, code: &str) -> anyhow::Result<()>;

    fn set_ctx_field(&self, name: &str, v: serde_json::Value) -> anyhow::Result<()>;

    fn call_global_fn(&self, name: &str) -> anyhow::Result<()>;

    fn install_dispatcher<F>(&self, dispatcher: F) -> anyhow::Result<()>
    where
        F: Fn(&mut MutationStore, &str, &[serde_json::Value]) -> anyhow::Result<serde_json::Value>
            + 'static;

    fn rebind_dispatcher(&self) -> anyhow::Result<()> {
        Ok(())
    }

    fn with_store_mut<R>(&self, f: impl FnOnce(&mut MutationStore) -> R) -> R;

    fn run_microtasks(&self) {}

    fn eval_json(&self, code: &str) -> anyhow::Result<serde_json::Value> {
        let _ = code;
        Ok(serde_json::Value::Null)
    }

    fn set_glsl_reflector(&self, f: GlslReflector) {
        self.with_store_mut(|store| store.set_glsl_reflector(f));
    }

    fn set_asset_reader(&self, f: AssetReader) {
        self.with_store_mut(|store| store.set_asset_reader(f));
    }

    fn set_image_decoder(&self, f: ImageDecoder) {
        self.with_store_mut(|store| store.set_image_decoder(f));
    }

    fn set_video_frame_decoder(&self, f: VideoFrameDecoder) {
        self.with_store_mut(|store| store.set_video_frame_decoder(f));
    }
}
