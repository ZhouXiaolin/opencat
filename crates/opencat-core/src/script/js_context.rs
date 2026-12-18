
use crate::script::recorder::MutationStore;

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

    fn set_glsl_reflector(
        &self,
        f: Box<dyn Fn(&str, &str) -> anyhow::Result<serde_json::Value> + Send>,
    ) {
        self.with_store_mut(|store| store.set_glsl_reflector(f));
    }

    fn set_asset_reader(&self, f: Box<dyn Fn(&str) -> anyhow::Result<Vec<u8>> + Send>) {
        self.with_store_mut(|store| store.set_asset_reader(f));
    }

    fn set_image_decoder(
        &self,
        f: Box<dyn Fn(&[u8]) -> anyhow::Result<(u32, u32, Vec<u8>)> + Send>,
    ) {
        self.with_store_mut(|store| store.set_image_decoder(f));
    }

    fn set_video_frame_decoder(
        &self,
        f: Box<dyn Fn(&str, f64) -> anyhow::Result<(Vec<u8>, u32, u32)> + Send>,
    ) {
        self.with_store_mut(|store| store.set_video_frame_decoder(f));
    }
}
