
use std::collections::HashMap;

use anyhow::{Result, anyhow};
use serde_json::json;

use crate::frame_ctx::ScriptFrameCtx;
use crate::script::dispatch::{binding_shim_js, dispatch_binding};
use crate::script::js_context::JsContext;
use crate::script::recorder::MutationRecorder;
use crate::script::runtime::install_runtime;
use crate::script::{
    ScriptDriverId, ScriptHost, ScriptTargetRegistry, ScriptTextSource, StyleMutations,
    driver_id_from_source,
};

const MICROTASK_DRAIN_PASSES: usize = 32;

pub struct ScriptRealm<C: JsContext> {
    ctx: C,
    runtime_installed: bool,
    installed: HashMap<u64, ()>,
    text_sources: HashMap<String, ScriptTextSource>,
    target_registry: Option<ScriptTargetRegistry>,
    applied_targets: Option<ScriptTargetRegistry>,
    collect_cache: Option<(u64, ScriptTargetRegistry)>,
    cache_sync: bool,
    apply_sync: bool,
    document_base: Option<String>,
    pending_gpu: Option<crate::ir::GpuSection>,
    last_gpu_drawn: HashMap<String, crate::script::recorder::GpuStreamRecord>,
    svg_filters: Option<std::sync::Arc<HashMap<String, (f32, f32)>>>,
}

impl<C: JsContext> ScriptRealm<C> {
    pub fn new(ctx: C) -> Result<Self> {
        Ok(Self {
            ctx,
            runtime_installed: false,
            installed: HashMap::new(),
            text_sources: HashMap::new(),
            target_registry: None,
            applied_targets: None,
            collect_cache: None,
            cache_sync: false,
            apply_sync: false,
            document_base: None,
            pending_gpu: None,
            last_gpu_drawn: HashMap::new(),
            svg_filters: None,
        })
    }

    pub fn set_document_base(&mut self, base: &str) {
        self.document_base = Some(base.to_string());
        if self.runtime_installed {
            let _ = self.ctx.set_ctx_field("__documentBase", json!(base));
        }
    }

    pub fn open() -> Result<Self> {
        Self::new(C::new()?)
    }

    pub fn ctx(&self) -> &C {
        &self.ctx
    }

    fn ensure_runtime(&mut self) -> Result<()> {
        if self.runtime_installed {
            return Ok(());
        }

        self.ctx.eval(
            "globalThis.ctx = globalThis.ctx || {\
             global:{time:0, duration:0, frame:0}, current:{time:0, duration:0, frame:0}, \
             __currentCanvasTarget:'',\
             __targetRegistry:{visual:Object.create(null),canvas:Object.create(null),nonVisual:Object.create(null)}\
         };\
         globalThis.__opencatDrivers = globalThis.__opencatDrivers || Object.create(null);",
        )?;
        self.ctx.install_dispatcher(dispatch_binding)?;
        self.ctx.eval(&binding_shim_js())?;

        self.ctx.eval(
            "var __opencatOriginalRandom = Math.random;\
             Math.random = function() {\
               var seed = (typeof ctx !== 'undefined' && ctx && ctx.current) ? Number(ctx.current.frame || 0) : 0;\
               return __util_random_seeded(seed + __opencatRandomCallIndex++);\
             };\
             globalThis.__opencatRandomCallIndex = 0;",
        )?;

        install_runtime(&self.ctx)?;
        if let Some(registry) = &self.target_registry {
            apply_target_registry(&self.ctx, registry)?;
            self.applied_targets = Some(registry.clone());
            self.apply_sync = true;
        }
        if let Some(base) = &self.document_base {
            self.ctx.set_ctx_field("__documentBase", json!(base))?;
        }
        if let Ok(v) = std::env::var("OC_G2_RENDERER") {
            self.ctx
                .eval(&format!("globalThis.OC_G2_RENDERER = {:?};", v))?;
        }
        if let Ok(v) = std::env::var("OC_G2_DEMO") {
            self.ctx
                .eval(&format!("globalThis.OC_G2_DEMO = {:?};", v))?;
        }
        self.runtime_installed = true;
        Ok(())
    }

    fn apply_frame_ctx(
        &mut self,
        frame_ctx: &ScriptFrameCtx,
        current_node_id: Option<&str>,
    ) -> Result<()> {
        self.ctx
            .with_store_mut(|s| s.reset_for_frame(frame_ctx.current_frame, frame_ctx.fps));
        self.ctx.eval(
            "if (globalThis.__ocContext2dNewFrame) globalThis.__ocContext2dNewFrame();\
             globalThis.__opencatRandomCallIndex = 0;",
        )?;

        if let Some(registry) = &self.target_registry {
            self.ctx.with_store_mut(|s| {
                if let Some(overlay) = s.tree_overlay_mut() {
                    overlay.begin_frame(&registry.declared_nodes);
                }
                s.set_text_styles(&registry.text_styles);
            });
        }
        self.ctx
            .with_store_mut(|s| s.set_viewport(frame_ctx.width as f32, frame_ctx.height as f32));
        let svg_filters = self.svg_filters.clone();
        self.ctx
            .with_store_mut(|s| s.set_svg_filters(svg_filters));

        self.ctx.with_store_mut(|s| {
            s.clear_text_sources();
            for (id, src) in &self.text_sources {
                s.register_text_source(id, src.clone());
            }
        });

        self.ctx.set_ctx_field(
            "global",
            json!({
                "time": frame_ctx.time_secs,
                "duration": frame_ctx.total_duration_secs,
                "frame": frame_ctx.frame as i64,
                "width": frame_ctx.width,
                "height": frame_ctx.height,
            }),
        )?;
        self.ctx.set_ctx_field(
            "current",
            json!({
                "time": frame_ctx.current_time_secs,
                "duration": frame_ctx.scene_duration_secs,
                "frame": frame_ctx.current_frame as i64,
            }),
        )?;
        self.ctx.set_ctx_field(
            "__currentCanvasTarget",
            json!(current_node_id.unwrap_or("")),
        )?;

        if !self.apply_sync
            && let Some(registry) = &self.target_registry
        {
            let unchanged = self
                .applied_targets
                .as_ref()
                .is_some_and(|prev| prev.targets_eq(registry));
            if !unchanged {
                apply_target_registry(&self.ctx, registry)?;
                self.applied_targets = Some(registry.clone());
            }
            self.apply_sync = true;
        }

        Ok(())
    }

    fn driver_fn_name(id: ScriptDriverId) -> String {
        format!("__opencatDriver_{}", id.0)
    }
}

impl<C: JsContext> ScriptHost for ScriptRealm<C> {
    fn text_styles(
        &self,
    ) -> &std::sync::Arc<HashMap<String, crate::style::ComputedTextStyle>> {
        static EMPTY: std::sync::OnceLock<
            std::sync::Arc<HashMap<String, crate::style::ComputedTextStyle>>,
        > = std::sync::OnceLock::new();
        self.target_registry
            .as_ref()
            .map(|registry| &registry.text_styles)
            .unwrap_or_else(|| EMPTY.get_or_init(Default::default))
    }

    fn install(&mut self, source: &str) -> Result<ScriptDriverId> {
        self.ensure_runtime()?;
        let id = driver_id_from_source(source);
        let fn_name = Self::driver_fn_name(id);
        if let std::collections::hash_map::Entry::Vacant(e) = self.installed.entry(id.0) {
            let run_fn = format!("globalThis.{fn_name} = function() {{\n{source}\n}};");
            self.ctx.eval(&run_fn)?;
            self.ctx.eval(&format!(
                "globalThis.__opencatDrivers['{}'] = globalThis.{fn_name};",
                id.0
            ))?;
            e.insert(());
        }
        Ok(id)
    }

    fn register_text_source(&mut self, node_id: &str, source: ScriptTextSource) {
        self.text_sources.insert(node_id.to_string(), source);
    }

    fn clear_text_sources(&mut self) {
        self.text_sources.clear();
    }

    fn run_frame(
        &mut self,
        driver: ScriptDriverId,
        frame_ctx: &ScriptFrameCtx,
        current_node_id: Option<&str>,
    ) -> Result<Vec<StyleMutations>> {
        if !self.installed.contains_key(&driver.0) {
            return Err(anyhow!("script driver {} not installed in realm", driver.0));
        }
        self.ensure_runtime()?;

        {
            #[cfg(feature = "profile")]
            let _span = tracing::span!(
                target: "render.scene",
                tracing::Level::TRACE,
                "script_apply_frame_ctx"
            )
            .entered();
            self.apply_frame_ctx(frame_ctx, current_node_id)?;
        }

        let frame_step = 1.0 / (frame_ctx.fps.max(1) as f64);
        self.ctx
            .eval(&format!("globalThis.__ocFrameStep = {frame_step};"))?;
        let fn_name = Self::driver_fn_name(driver);
        {
            #[cfg(feature = "profile")]
            let _span = tracing::span!(
                target: "render.scene",
                tracing::Level::TRACE,
                "script_driver_fn"
            )
            .entered();
            let ts_drv = crate::env::flag("OC_FRAME_TIMING").then(std::time::Instant::now);
            self.ctx.call_global_fn(&fn_name)?;
            if let Some(t) = ts_drv {
                crate::resolve::add_script_drv(t.elapsed());
            }
        }
        if let serde_json::Value::Object(cu) = self.ctx.eval_json("(globalThis.__ocCatchUp || null)")? {
            let at = cu.get("at").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let late = cu.get("late").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let fps = frame_ctx.fps.max(1) as f64;
            let step = 1.0 / fps;
            self.ctx.eval(
                "globalThis.__ocCatchUp = null; globalThis.__ocInCatchUp = true;",
            )?;
            let mut st = step;
            while st <= late + 1e-9 {
                let t = at + st;
                self.ctx.with_store_mut(|s| s.clear_canvas_mutations());
                self.ctx.set_ctx_field(
                    "current",
                    json!({
                        "time": t,
                        "duration": frame_ctx.scene_duration_secs,
                        "frame": (t * fps).round() as i64,
                    }),
                )?;
                self.ctx.eval(&format!("globalThis.__ocSetClock({t});"))?;
                self.ctx.call_global_fn(&fn_name)?;
                self.ctx.run_microtasks();
                self.ctx.eval("__ocFlushRaf();")?;
                st += step;
            }
            self.ctx.eval("globalThis.__ocInCatchUp = false;")?;
        }
        self.ctx.run_microtasks();
        {
            #[cfg(feature = "profile")]
            let _span = tracing::span!(
                target: "render.scene",
                tracing::Level::TRACE,
                "script_drain_microtasks"
            )
            .entered();
            let drain_timing = crate::env::flag("OC_FRAME_TIMING");
            let d0 = drain_timing.then(std::time::Instant::now);
            let d_hooks = d0.map(|t| t.elapsed());
            for _ in 0..MICROTASK_DRAIN_PASSES.min(3) {
                self.ctx.run_microtasks();
                self.ctx.eval("__ocFlushRaf();")?;
            }
            let d_raf = d0.map(|t| t.elapsed());
            self.ctx.eval(
                "globalThis.__ocHyperframes.dispatchSeek((globalThis.__ocClockMs() || 0) / 1000);",
            )?;
            self.ctx.eval(
                "if (globalThis.__ocSeekPending && globalThis.__ocSeekPending.length) { var ps = globalThis.__ocSeekPending; globalThis.__ocSeekPending = []; globalThis.__ocSeekSettled = false; var left = ps.length; var one = function () { if (--left === 0) globalThis.__ocSeekSettled = true; }; for (var i = 0; i < ps.length; i++) Promise.resolve(ps[i]).then(one, one); } else { globalThis.__ocSeekSettled = true; }",
            )?;
            for _ in 0..MICROTASK_DRAIN_PASSES {
                self.ctx.run_microtasks();
                if self
                    .ctx
                    .eval_json("globalThis.__ocSeekSettled === true")?
                    .as_bool()
                    .unwrap_or(false)
                {
                    break;
                }
                self.ctx.eval("__ocFlushRaf();")?;
            }
            let d_seek = d0.map(|t| t.elapsed());
            self.ctx.eval(
                "if (globalThis.__ocNativeCanvasFrameEnd) globalThis.__ocNativeCanvasFrameEnd();",
            )?;
            self.ctx.eval("if (globalThis.__ocFlushObservers) globalThis.__ocFlushObservers();")?;
            if let (Some(t0), Some(hooks), Some(raf), Some(seek)) = (d0, d_hooks, d_raf, d_seek) {
                let end = t0.elapsed();
                eprintln!(
                    "[timing-drain] hooks={:.1}ms raf-flush={:.1}ms hf-seek={:.1}ms frame-end={:.1}ms total={:.1}ms",
                    hooks.as_secs_f64() * 1e3,
                    (raf - hooks).as_secs_f64() * 1e3,
                    (seek - raf).as_secs_f64() * 1e3,
                    (end - seek).as_secs_f64() * 1e3,
                    end.as_secs_f64() * 1e3,
                );
            }
        }
        self.ctx
            .eval("if (globalThis.__ocSweepRegistries) globalThis.__ocSweepRegistries();")?;
        let queued = self.ctx.eval_json("(globalThis.__ocSvgSubtrees || [])")?;
        if let serde_json::Value::Array(nodes) = queued {
            let nodes: Vec<String> = nodes
                .into_iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
            if !nodes.is_empty() {
                self.ctx.eval("globalThis.__ocSvgSubtrees = [];")?;
                for node in nodes {
                    let markup = self.ctx.eval_json(&format!(
                        "globalThis.__ocSvgSubtreeMarkup ? globalThis.__ocSvgSubtreeMarkup({}) : null",
                        serde_json::to_string(&node)?
                    ))?;
                    if let serde_json::Value::String(markup) = markup
                        && !markup.is_empty()
                    {
                        self.ctx.with_store_mut(|s| s.set_canvas_svg(&node, markup));
                    }
                }
            }
        }
        self.pending_gpu = self.export_gpu_streams()?;
        if crate::env::flag("OC_TRACE_JSLOGS") {
            let logs = self
                .ctx
                .eval_json("(globalThis.__ocLogs || []).slice(-6)")?;
            eprintln!("[jslogs] {logs:?}");
            self.ctx
                .eval("if (typeof __ocLogs !== 'undefined') __ocLogs.length = 0;")?;
        }

        self.ctx
            .eval("if (globalThis.__ocFlushCanvasBatches) globalThis.__ocFlushCanvasBatches();")?;

        let snap = self.ctx.with_store_mut(|s| s.take_mutations());
        if crate::env::flag("OC_FRAME_TIMING") {
            let canvas_cmds: usize = snap
                .canvas_mutations
                .values()
                .map(|m| m.commands.len())
                .sum();
            eprintln!(
                "[timing-ops] style-nodes={} canvas-ids={} canvas-cmds={}",
                snap.mutations.len(),
                snap.canvas_mutations.len(),
                canvas_cmds,
            );
        }
        Ok(vec![snap])
    }

    fn set_target_registry(&mut self, registry: ScriptTargetRegistry) {
        self.target_registry = Some(registry);
        self.cache_sync = false;
        self.apply_sync = false;
    }

    fn set_svg_filters(
        &mut self,
        defs: Option<std::sync::Arc<HashMap<String, (f32, f32)>>>,
    ) {
        self.svg_filters = defs;
    }

    fn ensure_target_registry(&mut self, root_key: u64) -> bool {
        match &self.collect_cache {
            Some((key, registry)) if *key == root_key => {
                if !self.cache_sync
                    && self
                        .target_registry
                        .as_ref()
                        .is_none_or(|prev| !prev.targets_eq(registry))
                {
                    self.target_registry = Some(registry.clone());
                    self.applied_targets = None;
                    self.apply_sync = false;
                }
                self.cache_sync = true;
                true
            }
            _ => false,
        }
    }

    fn cache_target_registry(&mut self, root_key: u64, registry: ScriptTargetRegistry) {
        self.collect_cache = Some((root_key, registry.clone()));
        self.cache_sync = false;
    }

    fn take_frame_generated_images(&mut self) -> Vec<crate::ir::FrameGeneratedImage> {
        self.ctx
            .with_store_mut(|s| s.take_pending_generated_images())
    }

    fn take_gpu_streams(&mut self) -> Option<crate::ir::GpuSection> {
        self.pending_gpu.take()
    }

    fn set_initial_style_from_node(&mut self, id: &str, style: &crate::style::NodeStyle) {
        if self.ensure_runtime().is_err() {
            return;
        }
        self.ctx.with_store_mut(|s| {
            s.set_initial_style_from_node(id, style);
        });
    }

    fn push_computed_style(&mut self, id: &str, style: &crate::style::NodeStyle) {
        if self.ensure_runtime().is_err() {
            return;
        }
        self.ctx.with_store_mut(|s| s.push_computed_style(id, style));
    }

    fn text_leaf_ranges(&mut self, id: &str) -> Vec<(Vec<String>, usize, usize)> {
        self.ctx.with_store_mut(|s| s.text_leaf_ranges(id))
    }
}

impl<C: JsContext> ScriptRealm<C> {
    fn export_gpu_streams(&mut self) -> Result<Option<crate::ir::GpuSection>> {
        let mut streams = self.ctx.with_store_mut(|s| s.take_gpu_streams());
        for stream in &streams {
            if crate::pipeline::frame::gpu_stream_has_draw_call(&stream.ops) {
                self.last_gpu_drawn
                    .insert(stream.target_id.clone(), stream.clone());
            }
        }
        let present: std::collections::HashSet<String> =
            streams.iter().map(|s| s.target_id.clone()).collect();
        let mut reuse: std::collections::HashSet<String> = std::collections::HashSet::new();
        for stream in streams.iter_mut() {
            if !crate::pipeline::frame::gpu_stream_has_draw_call(&stream.ops)
                && let Some(rec) = self.last_gpu_drawn.get(&stream.target_id)
            {
                if stream.backend != 1
                    && stream.width == rec.width
                    && stream.height == rec.height
                    && stream.attrs_bits == rec.attrs_bits
                    && stream.backend == rec.backend
                {
                    reuse.insert(stream.target_id.clone());
                }
                stream.ops = rec.ops.clone();
                stream.bytes = rec.bytes.clone();
                stream.byte_ranges = rec.byte_ranges.clone();
            }
        }
        for (target_id, rec) in &self.last_gpu_drawn {
            if !present.contains(target_id) {
                streams.push(rec.clone());
            }
        }
        if streams.is_empty() {
            return Ok(None);
        }
        let mut section = Vec::with_capacity(streams.len());
        for stream in &streams {
            let mut hf = ahash::AHasher::default();
            use std::hash::{Hash, Hasher};
            stream.target_id.hash(&mut hf);
            stream.ops.hash(&mut hf);
            stream.bytes.hash(&mut hf);
            stream.byte_ranges.hash(&mut hf);
            stream.width.hash(&mut hf);
            stream.height.hash(&mut hf);
            stream.attrs_bits.hash(&mut hf);
            stream.backend.hash(&mut hf);
            let key = format!("gpu:{}:{:016x}", stream.target_id, hf.finish());
            let image_id = crate::ir::GeneratedImageId::from_key(&key);
            #[cfg(feature = "profile")]
            eprintln!(
                "OCEXPORT stream {} id {} ops_bytes {}",
                stream.target_id,
                image_id.0,
                stream.ops.len()
            );
            self.ctx.with_store_mut(|s| {
                s.record_frame_generated_image_deferred(
                    &stream.target_id,
                    image_id,
                    stream.x,
                    stream.y,
                    stream.width,
                    stream.height,
                );
            });
            let ops = if reuse.contains(&stream.target_id) {
                crate::ir::GpuOpFrame::default()
            } else {
                crate::ir::GpuOpFrame {
                    ops: stream.ops.clone(),
                    bytes: stream.bytes.clone(),
                    byte_ranges: stream.byte_ranges.clone(),
                }
            };
            section.push(crate::ir::GpuStream {
                image_id,
                target_id: stream.target_id.clone(),
                width: stream.width,
                height: stream.height,
                backend: if stream.backend == 1 {
                    crate::ir::GpuBackend::WebGPU
                } else {
                    crate::ir::GpuBackend::WebGL2
                },
                attrs: crate::ir::gpu_stream::ContextAttrs::unpack(stream.attrs_bits),
                ops,
            });
        }
        Ok(Some(crate::ir::GpuSection { streams: section }))
    }
}

pub fn apply_target_registry<C: JsContext>(ctx: &C, registry: &ScriptTargetRegistry) -> Result<()> {
    let visual: serde_json::Map<String, serde_json::Value> = registry
        .visual_ids
        .iter()
        .map(|k| (k.clone(), serde_json::Value::Bool(true)))
        .collect();
    let canvas: serde_json::Map<String, serde_json::Value> = registry
        .canvas_ids
        .iter()
        .map(|k| (k.clone(), serde_json::Value::Bool(true)))
        .collect();
    let non_visual: serde_json::Map<String, serde_json::Value> = registry
        .non_visual_ids
        .iter()
        .map(|k| (k.clone(), serde_json::Value::Bool(true)))
        .collect();
    let facts: serde_json::Map<String, serde_json::Value> = registry
        .facts
        .iter()
        .map(|(id, facts)| {
            (
                id.clone(),
                json!({
                    "tag": facts.tag,
                    "parent": facts.parent,
                    "d": facts.path_data,
                }),
            )
        })
        .collect();
    ctx.set_ctx_field(
        "__targetRegistry",
        json!({
            "visual": visual,
            "canvas": canvas,
            "nonVisual": non_visual,
            "facts": facts,
        }),
    )
}
