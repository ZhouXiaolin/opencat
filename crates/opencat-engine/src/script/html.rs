//! HTML 前端宿主侧（engine）：docs/html-align/DESIGN.md。
//!
//! HTML 文档提取宿主：html5ever 种子树灌进一次性 V8 realm，页面
//! 脚本（本地相对路径 / 远程抓取+磁盘缓存）在种子上构建最终树，
//! `__ocHtmlExtract()` 把最终树序列化回 DomElement JSON，交给
//! `parse::extract::from_extract`（`html` 标记已在那条链路打通）。
//!
//! 每帧 driver 自包含 HTML 标准层 + HyperFrames 扩展层：重物化种子树 → 重放页面脚本
//! （external 守卫只估一次，gsap 等库跨帧存活）→ wrap 过的 gsap 产物
//! pause + 绝对 seek —— write-out 即 seek，`frame = f(t)`。
//!
//! core 是确定性视频渲染器，不是浏览器内核。这里解释的是 HTML/JS 输入语义；
//! 帧状态仍由 `frame = f(t)` 重建，动画仍由 `animate = g(t)` 写入。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::resource::fetch::{build_http_client, build_preload_runtime, download_bytes};
use crate::script::EngineJsContext;
use opencat_core::parse::ParsedComposition;
use opencat_core::parse::dom::DomElement;
use opencat_core::parse::html::{HtmlScript, parse_html, scope_composition_css};
use opencat_core::parse::hyperframes;
use opencat_core::script::dispatch::{binding_shim_js, dispatch_binding};
use opencat_core::script::js_context::JsContext;

/// Parse an HTML composition source into a [`ParsedComposition`].
pub fn parse_with_base_dir(input: &str, base_dir: Option<&Path>) -> Result<ParsedComposition> {
    let (extract, driver) = extract_html_with_base_dir(input, base_dir)?;
    opencat_core::parse::extract::from_extract(&extract, &driver, base_dir)
}

/// script/link 的 src/href 解析：http(s) 走抓取+磁盘缓存，其余按 base_dir
/// 相对路径直读。
fn resolve_external(base_dir: &Path, url: &str) -> Result<String> {
    if url.starts_with("http://") || url.starts_with("https://") {
        fetch_remote_text(base_dir, url)
    } else {
        let path = base_dir.join(url);
        std::fs::read_to_string(&path)
            .with_context(|| format!("html: failed to read `{url}` ({})", path.display()))
    }
}

/// URL → 缓存文件名：非字母数字折叠成 `_` 并截断。缓存只是确定性保障
/// （同 URL 稳定映射），不追求密码学键。
fn cache_file_name(url: &str) -> String {
    let mut name: String = url
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    name.truncate(120);
    name
}

/// 远程资源抓取 + 磁盘缓存（`base_dir/.oc-cache/net/`）：命中读盘，未命中
/// 下载写盘——同输入逐字节可复现（DESIGN.md 的网络确定性）。
fn fetch_remote_text(base_dir: &Path, url: &str) -> Result<String> {
    let (_, bytes) = fetch_remote_bytes(base_dir, url)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// [`fetch_remote_text`] 的字节版：返回（缓存文件相对 base_dir 的路径，字节）。
pub(crate) fn fetch_remote_bytes(base_dir: &Path, url: &str) -> Result<(PathBuf, Vec<u8>)> {
    let rel = Path::new(".oc-cache")
        .join("net")
        .join(cache_file_name(url));
    let path = base_dir.join(&rel);
    if let Ok(bytes) = std::fs::read(&path) {
        return Ok((rel, bytes));
    }
    let dir = base_dir.join(".oc-cache").join("net");
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("html: failed to create cache dir {}", dir.display()))?;
    let client = build_http_client("html: failed to build http client")?;
    let rt = build_preload_runtime("html remote resources")?;
    // 代理/TLS 偶发断连：重试 3 次，只有连续失败才上报。
    let mut last: Option<anyhow::Error> = None;
    for _ in 0..3 {
        match rt.block_on(download_bytes(&client, url)) {
            Ok(bytes) => {
                std::fs::write(&path, &bytes)
                    .with_context(|| format!("html: failed to write cache {}", path.display()))?;
                return Ok((rel, bytes));
            }
            Err(err) => {
                last = Some(err);
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
    }
    Err(last.expect("loop ran at least once"))
}

/// 语句结束位置：`;` 只在括号与引号之外才是终结符。
fn find_statement_end(s: &str) -> usize {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ';' if depth == 0 => return i,
                _ => {}
            },
        }
    }
    s.len()
}

/// 展开 CSS 文本里的 `@import`：拼接后 `@import` 不在表首、解析器按规范
/// 丢弃，这里按文本取出 url 抓取（远程走缓存，本地按 base_dir），返回被
/// 引入的样式文本（只服务 `@font-face` 等与规则序无关的声明）。
fn expand_css_imports(base_dir: &Path, css: &str) -> Result<String> {
    let mut out = String::new();
    let mut rest = css;
    while let Some(at) = rest.find("@import") {
        rest = &rest[at + "@import".len()..];
        // `;` 只有括号与引号之外才终结语句：Google Fonts 的查询串里带
        // 分号（权重后缀），按裸 `;` 切会把后面的族名整段丢掉。
        let end = find_statement_end(rest);
        let stmt = rest[..end].trim();
        let target = stmt
            .strip_prefix("url(")
            .and_then(|s| s.split(')').next())
            .unwrap_or(stmt)
            .trim()
            .trim_matches(|c| c == '"' || c == '\'');
        if !target.is_empty() {
            // 浏览器语义：@import 取不到就跳过该样式表，不中断文档。
            match resolve_external(base_dir, target) {
                Ok(text) => {
                    out.push('\n');
                    out.push_str(&text);
                }
                Err(err) => eprintln!("html: @import `{target}` 失败，跳过：{err:#}"),
            }
        }
        rest = &rest[end..];
    }
    Ok(out)
}

/// `@font-face` → 文档字体清单项（族名，相对 base_dir 的字体文件路径，字节）。
/// 远程字体落 `.oc-cache/net`（与脚本/样式同一缓存）；woff2 解码为 TTF
/// 后落 `.oc-cache/fonts`（fontdb 只认 TTF/OTF），woff 1.0 跳过。同一
/// 文件多次声明只收一次。
/// 返回值附带文档声明的全部 @font-face 族名（含未收集的 woff2 面），
/// 供默认字体注入判断「文档已带此族」。
fn css_font_faces(
    base_dir: &Path,
    css: &str,
) -> Result<(Vec<(String, PathBuf, Vec<u8>)>, Vec<String>)> {
    let sheet = opencat_core::css::CssStylesheet::parse(css)?;
    let declared: Vec<String> = sheet.font_faces.iter().map(|f| f.family.clone()).collect();
    let mut out: Vec<(String, PathBuf, Vec<u8>)> = Vec::new();
    for face in &sheet.font_faces {
        // woff2 放行（解码见下）；woff 1.0（zlib per-table）语料未命中，仍跳过。
        let Some(url) = face.urls.iter().find(|u| {
            let lower = u.split(['?', '#']).next().unwrap_or(u).to_ascii_lowercase();
            !lower.ends_with(".woff")
        }) else {
            eprintln!("html: @font-face `{}` 只有 woff 源，跳过", face.family);
            continue;
        };
        let (rel, bytes) = if url.starts_with("http://") || url.starts_with("https://") {
            // 浏览器语义：字体下载失败只影响该 face，文档继续。
            match fetch_remote_bytes(base_dir, url) {
                Ok(pair) => pair,
                Err(err) => {
                    eprintln!("html: @font-face `{}` 下载失败，跳过：{err:#}", face.family);
                    continue;
                }
            }
        } else {
            let rel = PathBuf::from(url);
            let bytes = std::fs::read(base_dir.join(&rel))
                .with_context(|| format!("html: failed to read font `{url}`"))?;
            (rel, bytes)
        };
        // woff2 → TTF：渲染期清单只传路径，解码产物落 `.oc-cache/fonts/`
        // （与 append_default_html_fonts 同模式），rel 改指缓存——prepare 按
        // 路径重读时拿到的是 TTF。提取期 db 直接吃解码后的字节。
        // 解码失败回退「跳过该 face」语义（浏览器容错：坏字体面不炸文档；
        // 硬失败会让此前靠兜底字体出片的工程整体变挂——hero 回归的教训）。
        let is_woff2 = url
            .split(['?', '#'])
            .next()
            .unwrap_or(url)
            .to_ascii_lowercase()
            .ends_with(".woff2");
        let (rel, bytes) = if is_woff2 {
            let dir = base_dir.join(".oc-cache").join("fonts");
            let name = format!(
                "woff2-{}.ttf",
                cache_file_name(url.split(['?', '#']).next().unwrap_or(url))
            );
            let cache_rel = PathBuf::from(".oc-cache/fonts").join(&name);
            let cache_path = dir.join(&name);
            let cached = std::fs::read(&cache_path)
                .ok()
                .filter(|b| !b.starts_with(b"wOF2"));
            if let Some(cached) = cached {
                (cache_rel, cached)
            } else {
                let decoded = opencat_core::fonts::decode_woff2_if_needed(bytes);
                if decoded.starts_with(b"wOF2") {
                    eprintln!("html: @font-face `{}` woff2 解码失败，跳过", face.family);
                    continue;
                }
                if let Err(err) =
                    std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&cache_path, &decoded))
                {
                    eprintln!("html: woff2 缓存写盘失败：{err:#}");
                }
                (cache_rel, decoded)
            }
        } else {
            // 非 woff2：decode_woff2_if_needed 对非 `wOF2`
            // magic 原样返回，decoded 即原始字节。
            let decoded = opencat_core::fonts::decode_woff2_if_needed(bytes);
            (rel, decoded)
        };
        if out.iter().all(|(_, p, _)| *p != rel) {
            out.push((face.family.clone(), rel, bytes));
        }
    }
    // 同族多子集（`latin` / `latin-ext` 的 unicode-range 切分）按「覆盖
    // Basic Latin 的面优先」稳定排序：fontdb 取该 (族, 字重, 风格) 下先
    // 注册的面，子集顺序反过来会让 ASCII 落到无字形的面上（见
    // `fonts::covers_basic_latin`）。
    let covers: Vec<bool> = out
        .iter()
        .map(|(_, _, bytes)| opencat_core::fonts::covers_basic_latin(bytes))
        .collect();
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by_key(|i| (&out[*i].0, !covers[*i]));
    let sorted = order
        .into_iter()
        .map(|i| out[i].clone())
        .collect::<Vec<_>>();
    Ok((sorted, declared))
}

/// 页面声明了某字体族却没带 @font-face 时，补引擎内置品牌字体面
/// （hyperframes 参考环境的运行时默认注入：参考标题字重 ≥700 实测落
/// 700 面——Inter 只有 400/500/600/700，没有 800/900）。字节落
/// `.oc-cache/fonts/`：清单要的是路径，磁盘缓存保证渲染确定性。
/// 文档已声明同族 @font-face 则整族跳过（文档面优先，浏览器语义）。
fn append_default_html_fonts(
    base_dir: &Path,
    css: &str,
    mut faces: Vec<(String, PathBuf, Vec<u8>)>,
    declared: &[String],
) -> Vec<(String, PathBuf, Vec<u8>)> {
    for face in crate::fonts::html_default_font_faces() {
        let family = face.family;
        if declared.iter().any(|d| d.eq_ignore_ascii_case(family)) {
            continue;
        }
        // 粗筛：页面没引用这个族就不注入（省 ~1.6MB 加载与缓存落盘）。
        if !css.contains(family) {
            continue;
        }
        let dir = base_dir.join(".oc-cache").join("fonts");
        let path = dir.join(face.file);
        if !path.exists() {
            if let Err(err) =
                std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, face.bytes))
            {
                eprintln!("html: 默认字体 `{family}` 缓存失败，跳过：{err:#}");
                continue;
            }
        }
        let rel = PathBuf::from(".oc-cache/fonts").join(face.file);
        if faces.iter().all(|(_, p, _)| *p != rel) {
            faces.push((family.to_string(), rel, face.bytes.to_vec()));
        }
    }
    faces
}

/// 评估页面脚本并提取最终树：返回 extract payload（`{meta, css, tree, html}`）
/// 加每帧 driver 源。
pub fn extract_html_with_base_dir(input: &str, base_dir: Option<&Path>) -> Result<(Value, String)> {
    let doc = parse_html(input, 30)?;
    let base = base_dir.unwrap_or_else(|| Path::new("."));

    // 侧通道样式：`<link rel=stylesheet>` 文本并进 `<style>` 级联尾部（文档序）。
    let mut css_text = doc.css_text.clone();
    for link in &doc.links {
        if link.rel.eq_ignore_ascii_case("stylesheet") {
            css_text.push('\n');
            css_text.push_str(&resolve_external(base, &link.href)?);
        }
    }

    // meta 直接取 parse_html 的根选择结果（data-composition-id 根的
    // data-width/height/fps/duration）。不能从 protos 随便取一个——HashMap
    // 迭代序不确定，会随机落到子场景的 3s 缺省时长上。
    let meta = doc.meta.clone();

    let mut tree = doc
        .root
        .clone()
        .ok_or_else(|| anyhow::anyhow!("html: no composition root (data-composition-id)"))?;

    // 嵌套 composition（`data-composition-src`）：子工程内联进宿主元素，它的
    // `<style>` 按宿主作用域改写后并进同一级联，脚本带时间基准并进同一序列。
    // 子工程在浏览器里由 hyperframes 的 runtime 单独装载，脚本只看到自己的
    // 子树；查询面由根选择器（`[data-composition-id="…"]`）收窄到子根上
    // （子根被挂进宿主，`page` 层不变）。
    let mut scripts = doc.scripts.clone();
    // 子文档 src 脚本的撞车 id 改写文本（归一路径 → 改写后全文），driver
    // 读取时按同键替换——保持「同 src 只估一次」的去重语义。
    let mut src_rewrites = std::collections::HashMap::new();
    // composition id → 全局起点秒：异步登记的 timeline 按它补 seek。
    let mut comp_offsets: Vec<(String, f64)> = composition_id(&tree)
        .map(|id| (id, 0.0))
        .into_iter()
        .collect();
    if !doc.composition_hosts.is_empty() {
        splice_nested_hosts(
            &mut tree,
            &mut css_text,
            &mut scripts,
            base,
            0.0,
            &mut src_rewrites,
            &mut comp_offsets,
        )?;
    }

    // `@import`（子工程 `<style>` 里的 Google Fonts 等）展开 + `@font-face`
    // → 文档字体清单：提取期 measureText 与渲染期排版用同一批字体。
    let imported = expand_css_imports(base, &css_text)?;
    css_text.push_str(&imported);
    let (css_fonts, declared_families) = css_font_faces(base, &css_text)?;
    let css_fonts = append_default_html_fonts(base, &css_text, css_fonts, &declared_families);

    let seed = json!({
        "meta": meta,
        "tree": tree,
        "css": css_text,
        "html": true,
        "head_meta": doc.head_meta,
    });

    let driver = build_html_driver(
        &scripts,
        base,
        &seed,
        doc.import_map.as_deref(),
        &src_rewrites,
        &comp_offsets,
    )?;
    if let Some(path) = std::env::var_os("OC_DUMP_DRIVER") {
        let _ = std::fs::write(&path, &driver);
    }

    // 提取 realm：`ScriptRealm::ensure_runtime` 的最小镜像（ctx 全局 +
    // dispatcher + binding shim——V8JsContext 自带 MutationStore，store 绑定
    // 在提取期就是真的，ctx.surface/measureText 可用），然后与 ensure_runtime
    // 同序的平台面。driver 头部的 HTML 标准层 + HyperFrames 扩展层一起
    // 完成 document 换皮与播放器协议装配。
    //
    // hyperframes 页面脚本在提取期就调 measureText（k3 pillDims），而 scoped
    // fontdb 要到 prepare 才装——这里按 engine fallback 目录（含系统字体）
    // 现建一个 db 作用住整个提取。
    let fallback_dirs: Vec<String> = crate::fonts::engine_font_fallback_dirs()
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let fallback_refs: Vec<&str> = fallback_dirs.iter().map(|s| s.as_str()).collect();
    let mut db = opencat_core::text::extend_font_db_with_dirs(
        &opencat_core::text::empty_font_db(),
        &fallback_refs,
    );
    for (family, _, bytes) in &css_fonts {
        opencat_core::fonts::load_css_face(&mut db, bytes.clone(), family);
    }
    let db = std::sync::Arc::new(db);
    let (mut extract, driver) = opencat_core::text::scope_font_db(
        &db,
        || -> Result<(Value, String)> {
            let ctx = EngineJsContext::new()?;
            ctx.eval(
            "globalThis.ctx = globalThis.ctx || {\
             global:{time:0, duration:0, frame:0}, current:{time:0, duration:0, frame:0}, \
             __currentCanvasTarget:'',\
             __targetRegistry:{visual:Object.create(null),canvas:Object.create(null),nonVisual:Object.create(null)}\
         };\
         globalThis.__opencatDrivers = globalThis.__opencatDrivers || Object.create(null);",
        )?;
            ctx.install_dispatcher(dispatch_binding)?;
            ctx.eval(&binding_shim_js())?;
            ctx.eval(
                "var __opencatOriginalRandom = Math.random;\
                 Math.random = function() {\
                   var seed = (typeof ctx !== 'undefined' && ctx && ctx.current) ? Number(ctx.current.frame || 0) : 0;\
                   return __util_random_seeded(seed + __opencatRandomCallIndex++);\
                 };\
                 globalThis.__opencatRandomCallIndex = 0;",
            )?;
            // Runtime 安装序唯一来自 manifest（runtime::install_runtime）：
            // 与渲染 realm 同序，顺序不变量登记在清单条目注释里。
            opencat_core::script::runtime::install_runtime(&ctx)?;
            crate::script::bridge::install_asset_bridge(&ctx, base);
            ctx.eval(&driver)?;
            // 页面脚本常把「建 DOM / 登记 timeline」放在 async 续体里：
            // `await document.fonts.ready` / `await fetch(...)` 走微任务，而
            // `await new Promise(r => setTimeout(r, ...))` 走 rAF 帧队列
            // （dom_api.js 把 setTimeout 降级到 requestAnimationFrame）。提取期
            // 没有帧宿主来 drain __ocRafQueue，只跑微任务会让这类续体永久挂起
            // ——timeline-launch act2 的聊天气泡全段缺失、liquid 的 three 层不亮
            // 都是这个根因。这里按「微任务 → 帧队列」交替排空。单 pass 后每轮
            // flush 只跑一批：一条 setTimeout 轮询链每轮恰好推进一次
            // （await 续体走微任务，下一个 setTimeout 入队等下一轮），轮数须盖过
            // 页面里最长的轮询（act2 等 lottie 40 次）——有界 64 轮。
            // drain 只发生在提取期建树阶段；逐帧渲染仍由 realm 的帧宿主冲刷，
            // 帧内容依旧是 t 的纯函数（frame = f(t)）。
            for round in 0..64 {
                // 虚拟钟 setTimeout 的提取期水位：提取期钟恒 0，带 delay 的
                // setTimeout 续体（页面库轮询）靠这里按 16ms/轮推进——与旧
                // 「每 drain 轮一步」的推进能力同量级。渲染 realm 全新重建，
                // 水位不跨进程，逐帧判定回到真钟（__ocClockMs）。
                let _ = ctx.eval(&format!(
                    "if (globalThis.__ocVirtTimerAdvance) globalThis.__ocVirtTimerAdvance({});",
                    (round + 1) * 16
                ));
                ctx.run_microtasks();
                let pending = ctx.eval_json(
                "(function(){ return globalThis.__ocRafQueue ? globalThis.__ocRafQueue.length : 0; })()",
            )?;
                if pending.as_u64().unwrap_or(0) == 0 {
                    break;
                }
                ctx.eval("globalThis.__ocFlushRaf();")?;
            }
            ctx.run_microtasks();
            ctx.eval("if (globalThis.__ocFlushObservers) globalThis.__ocFlushObservers();")?;
            // 动画驱动 = 虚拟 rAF（driver 逐帧段 setClock + 帧宿主 flush +
            // 幂等补 play）；构建期只负责把 async 续体落定、树提出来。
            let extract = eval_json_string(&ctx, "globalThis.__ocHtmlExtract()")?;
            if let Some(path) = std::env::var_os("OC_DUMP_EXTRACT") {
                let _ = std::fs::write(&path, serde_json::to_string_pretty(&extract)?);
            }
            Ok((extract, driver))
        },
    )?;
    if !css_fonts.is_empty() {
        let faces: Vec<Value> = css_fonts
            .iter()
            .enumerate()
            .map(|(i, (family, rel, _))| {
                json!({
                    "id": format!("css-font-{i}"),
                    "family": family,
                    "path": rel.to_string_lossy().replace('\\', "/"),
                })
            })
            .collect();
        extract["fonts"] = json!({ "css": true, "faces": faces });
    }
    Ok((extract, driver))
}

/// 嵌套 composition 展开：每个 `data-composition-src` 宿主的子工程根成为该
/// 宿主的唯一子节点；子工程的 `<style>` 并进同一级联，脚本带时间基准并进
/// 同一序列。递归处理子工程里的再嵌套，偏移在子工程自己的时间轴上累加。
fn splice_nested_hosts(
    root: &mut DomElement,
    css: &mut String,
    scripts: &mut Vec<HtmlScript>,
    base_dir: &Path,
    offset: f64,
    src_rewrites: &mut std::collections::HashMap<String, String>,
    comp_offsets: &mut Vec<(String, f64)>,
) -> Result<()> {
    let mut hosts: Vec<NestedHost> = Vec::new();
    collect_hosts(root, &mut hosts);
    // 宿主树已占用的 id 集（作者 id + 合成 id）：子文档的作者 id 与之撞车
    // 时整文档一致改写（树内 + CSS id 选择器），子文档脚本照旧按作者 id 查
    // 自己的子树——查询面（querySelector）按 composition 根收窄，改写后
    // 树内 id 与选择器同步，语义不变。
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    collect_ids(root, &mut taken);
    for (host_id, src, start, host_duration, scope) in hosts {
        let text = resolve_external(base_dir, &src)?;
        // 合成 id 带宿主 id 前缀：子文档的 `hf-N` 与宿主的 `hf-N` 会撞在
        // 同一棵树里。作者 id 的撞车改写在 core（parse_html_prefixed 以
        // `taken` 为已占集）。
        let sub = opencat_core::parse::html::parse_html_prefixed_excluded(
            &text,
            30,
            &format!("{host_id}-"),
            &taken,
        )
        .with_context(|| format!("html: failed to parse nested composition `{src}`"))?;
        let mut sub_root = sub.root.clone().ok_or_else(|| {
            anyhow::anyhow!("html: nested composition `{src}` has no composition root")
        })?;
        let sub_offset = offset + start;
        let sub_comp_id = composition_id(&sub_root);
        if let Some(id) = &sub_comp_id {
            comp_offsets.push((id.clone(), sub_offset));
        }
        // 子文档资产相对子文档目录（hyperframes composition 协议，参考端同
        // 语义）：`./`/`../` 形态的媒体路径按子文档所在目录归一为相对主
        // base_dir——prepare 按 path 直读，不归一就是 `missing host input`
        // （variables/frame-md 语料）。
        let sub_dir = match src.rfind('/') {
            Some(i) => &src[..i],
            None => "",
        };
        rewrite_asset_paths(&mut sub_root, sub_dir);
        // 子文档的可见窗（data-start）是子文档局部时间，引擎按全局秒判窗：
        // 先平移再递归（再嵌套的子根在递归里按自己的偏移平移，不重复叠加）。
        shift_clip_starts(&mut sub_root, sub_offset);
        // 宿主槽位时长是可见权威：子文档根的 data-duration 是内容时长
        // （如 flex-shader 的 0.94s 内容对 1.20s 槽位——尾部 `tl.to({},{})`
        // 补齐持帧）。按子时长切窗会把整组合提前隐藏，参考端持帧到槽尾。
        if let Some(host_duration) = host_duration
            && let DomElement::Div {
                data_duration: Some(dur),
                ..
            } = &mut sub_root
            && *dur < host_duration
        {
            *dur = host_duration;
        }
        splice_nested_hosts(
            &mut sub_root,
            css,
            scripts,
            base_dir,
            sub_offset,
            src_rewrites,
            comp_offsets,
        )?;
        // 子文档样式（link 与 `<style>`）按宿主收窄：浏览器端 hyperframes
        // 装载时同样给每条规则加 composition 作用域前缀。
        for link in &sub.links {
            if link.rel.eq_ignore_ascii_case("stylesheet") {
                let href = rewrite_rel_path(&link.href, sub_dir);
                css.push('\n');
                css.push_str(&scope_composition_css(
                    &resolve_external(base_dir, &href)?,
                    &scope,
                ));
            }
        }
        // 子文档 CSS 的相对 url(...)（@font-face 的 `../fonts/…` 等）同样
        // 相对子文档目录——按 sub_dir 归一，css_font_faces 才能按主 base_dir
        // 读到（woff2 放行后 pr-to-video 语料暴露）。link href 同语义。
        css.push('\n');
        css.push_str(&scope_composition_css(
            &rewrite_css_asset_urls(&sub.css_text, sub_dir),
            &scope,
        ));
        for script in &sub.scripts {
            let mut script = script.clone();
            script.start += sub_offset;
            // 撞车改写的作者 id 同步进脚本文本：查询面是全局单树，改名后
            // `#old` 按作者 id 查询落空（spacex `#tk` 语料——三份子文档同名
            // id）。inline 直接重写；src 文本在 build_html_driver 读取时按
            // `src_rewrites` 表替换（同键保同库去重语义）。module 文本走
            // 模块图装载，不在此列。
            if !sub.id_renames.is_empty() {
                if let Some(code) = script.inline.as_mut() {
                    rewrite_id_selectors(code, &sub.id_renames);
                }
                if let (Some(src), false) = (&script.src, script.module) {
                    let norm = rewrite_rel_path(src, sub_dir);
                    if let Ok(code) = resolve_external(base_dir, &norm) {
                        let mut rewritten = code;
                        rewrite_id_selectors(&mut rewritten, &sub.id_renames);
                        src_rewrites.insert(norm.clone(), rewritten);
                        script.src = Some(norm);
                    }
                }
            }
            // 内联 classic 脚本按子组合根收窄查询面（HF 子组合作用域）。
            if let (Some(id), Some(code), false) =
                (&sub_comp_id, script.inline.as_mut(), script.module)
            {
                *code = wrap_scoped_composition_script(code, id);
            }
            scripts.push(script);
        }
        // 改写后的子文档 id 并回已占集：同一宿主树的多个 composition 之间
        // 也不撞。
        collect_ids(&sub_root, &mut taken);
        if let Some(host) = find_element_mut(root, &host_id)
            && let Some(children) = host.children_mut()
        {
            children.clear();
            children.push(sub_root);
        }
    }
    Ok(())
}

/// hyperframes 子组合脚本作用域（HF `wrapScopedCompositionScript` 同语义，
/// `packages/core/src/compiler/compositionScoping.ts`）：子文档内联脚本里的
/// `document` 查询与 gsap 字符串目标收窄到本组合根子树——子组合的 timeline
/// 动不了宿主上的元素（timeline-launch act4）。外链与 module 脚本不包（HF
/// 同）。脚本在函数体内执行，顶层声明不再落全局（HF 同）。
const SCOPED_COMPOSITION_PRELUDE: &str = r#"var __hfRoot = null;
var __hfFindRoot = function () {
    if (!__hfRoot) __hfRoot = __hfBaseDocument.querySelector(__hfRootSelector);
    return __hfRoot;
};
var __hfContains = function (node) {
    var root = __hfFindRoot();
    return !root || node === root || root.contains(node);
};
var __hfQueryAll = function (selector) {
    var root = __hfFindRoot();
    if (!root || typeof selector !== 'string') return __hfBaseDocument.querySelectorAll(selector);
    return Array.prototype.filter.call(__hfBaseDocument.querySelectorAll(selector), __hfContains);
};
var __hfQueryOne = function (selector) { return __hfQueryAll(selector)[0] || null; };
var __hfGetElementById = function (id) {
    var found = __hfBaseDocument.getElementById(id);
    if (found && __hfContains(found)) return found;
    var root = __hfFindRoot();
    if (!root) return found || null;
    if (root.id === String(id)) return root;
    return root.querySelector('[id="' + String(id).replace(/"/g, '\\"') + '"]') || null;
};
var __hfDocument = new Proxy(__hfBaseDocument, {
    get: function (target, prop) {
        if (prop === 'querySelector') return __hfQueryOne;
        if (prop === 'querySelectorAll') return __hfQueryAll;
        if (prop === 'getElementById') return __hfGetElementById;
        var value = Reflect.get(target, prop, target);
        return typeof value === 'function' ? value.bind(target) : value;
    },
});
var __hfResolveTarget = function (target) {
    if (typeof target === 'string') return __hfQueryAll(target);
    if (!Array.isArray(target)) return target;
    return target.reduce(function (acc, item) {
        if (typeof item === 'string') return acc.concat(Array.prototype.slice.call(__hfQueryAll(item)));
        acc.push(item);
        return acc;
    }, []);
};
var __hfScopedMethod = function (owner, original) {
    return function (target) {
        var args = Array.prototype.slice.call(arguments);
        args[0] = __hfResolveTarget(target);
        return original.apply(owner, args);
    };
};
var __hfScopeTimeline = function (tl) {
    if (tl) ['to', 'from', 'fromTo', 'set'].forEach(function (method) {
        if (typeof tl[method] === 'function') tl[method] = __hfScopedMethod(tl, tl[method]);
    });
    return tl;
};
var __hfGsap = !__hfBaseGsap ? __hfBaseGsap : new Proxy(__hfBaseGsap, {
    get: function (target, prop) {
        if (prop === 'timeline') {
            return function () { return __hfScopeTimeline(target.timeline.apply(target, arguments)); };
        }
        if (prop === 'to' || prop === 'from' || prop === 'fromTo' || prop === 'set') {
            return __hfScopedMethod(target, target[prop]);
        }
        if (prop === 'utils' && target.utils) {
            return new Proxy(target.utils, {
                get: function (utils, name) {
                    if (name === 'toArray') {
                        return function (first) {
                            var args = Array.prototype.slice.call(arguments);
                            args[0] = __hfResolveTarget(first);
                            return utils.toArray.apply(utils, args);
                        };
                    }
                    if (name === 'selector') {
                        return function (base) {
                            var root = (typeof base === 'string' ? __hfQueryOne(base) : base) || __hfFindRoot();
                            return function (selector) {
                                if (!root || typeof selector !== 'string') return [];
                                return Array.prototype.filter.call(__hfBaseDocument.querySelectorAll(selector), function (node) {
                                    return node === root || root.contains(node);
                                });
                            };
                        };
                    }
                    var value = Reflect.get(utils, name, utils);
                    return typeof value === 'function' ? value.bind(utils) : value;
                },
            });
        }
        var value = Reflect.get(target, prop, target);
        return typeof value === 'function' ? value.bind(target) : value;
    },
});
(function (document, gsap) {
"#;

fn wrap_scoped_composition_script(source: &str, comp_id: &str) -> String {
    let selector = format!(
        "[{}=\"{}\"]",
        hyperframes::attr::COMPOSITION_ID,
        comp_id.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let mut out = String::with_capacity(source.len() + SCOPED_COMPOSITION_PRELUDE.len() + 256);
    out.push_str("(function () {\nvar __hfRootSelector = ");
    out.push_str(&serde_json::to_string(&selector).unwrap_or_default());
    out.push_str(";\nvar __hfBaseDocument = document;\n");
    out.push_str("var __hfBaseGsap = typeof gsap === 'undefined' ? window.gsap : gsap;\n");
    out.push_str(SCOPED_COMPOSITION_PRELUDE);
    out.push_str(source);
    out.push_str("\n}).call(window, __hfDocument, __hfGsap);\n})();\n");
    out
}

/// `./`/`../` 开头的相对路径按子文档目录归一为主 base_dir 相对路径；
/// 其余（裸相对/远程/数据 URI）原样返回。
fn rewrite_rel_path(path: &str, sub_dir: &str) -> String {
    if path.starts_with("./") || path.starts_with("../") {
        let joined = if sub_dir.is_empty() {
            path.to_string()
        } else {
            format!("{sub_dir}/{path}")
        };
        module_key(&joined)
    } else {
        path.to_string()
    }
}

/// 子文档 CSS 文本里 `url(...)` 的相对引用归一（@font-face src 等）。
fn rewrite_css_asset_urls(css: &str, sub_dir: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(at) = rest.find("url(") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 4..];
        let Some(close) = tail.find(')') else {
            out.push_str("url(");
            rest = tail;
            break;
        };
        let inner = tail[..close].trim();
        let unquoted = inner.trim_matches(|c| c == '\'' || c == '"');
        out.push_str("url(");
        if unquoted.starts_with("./") || unquoted.starts_with("../") {
            out.push_str(&rewrite_rel_path(unquoted, sub_dir));
        } else {
            out.push_str(inner);
        }
        out.push(')');
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    out
}

/// 脚本文本里的 `#old` id 选择器同步改写（querySelector/gsap 字符串等）。
/// 词边界 = 后随字符不是 ident 字符（字母/数字/`-`/`_`），与 CSS 侧
/// `rewrite_css_ids` 同规则。裸字符串 id（`getElementById('old')`）不在此
/// 处理面——现网语料的子文档查询全走选择器形态。
fn rewrite_id_selectors(code: &mut String, renames: &std::collections::HashMap<String, String>) {
    for (old, new) in renames {
        let needle = format!("#{old}");
        let mut out = String::with_capacity(code.len());
        let mut rest = code.as_str();
        while let Some(at) = rest.find(&needle) {
            out.push_str(&rest[..at]);
            let after = &rest[at + needle.len()..];
            let boundary = after
                .chars()
                .next()
                .is_none_or(|c| !matches!(c, 'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_'));
            if boundary {
                out.push('#');
                out.push_str(new);
            } else {
                out.push_str(&needle);
            }
            rest = after;
        }
        out.push_str(rest);
        *code = out;
    }
}

/// 子树资产路径按子文档目录归一：`./`/`../` 开头的媒体路径（video/image/
/// lottie/audio 的 path）与内联 `style` 里的 `url()` 相对 `sub_dir` 归一为主
/// base_dir 相对路径。裸相对（`assets/…`）与远程 URL 不动——前者按主 base
/// 语义已是现网行为，后者无目录语义。
fn rewrite_asset_paths(el: &mut DomElement, sub_dir: &str) {
    let rewrite = |p: &mut Option<String>| {
        if let Some(path) = p {
            *path = rewrite_rel_path(path, sub_dir);
        }
    };
    match el {
        DomElement::Video { path, .. } => rewrite(path),
        DomElement::Image { path, .. } => rewrite(path),
        DomElement::Lottie { path, .. } => rewrite(path),
        DomElement::Audio { path, .. } => rewrite(path),
        _ => {}
    }
    if let Some(Some(style)) = el.inline_style_mut()
        && style.contains("url(")
    {
        *style = rewrite_css_asset_urls(style, sub_dir);
    }
    if let Some(children) = el.children_mut() {
        for child in children {
            rewrite_asset_paths(child, sub_dir);
        }
    }
}

/// 子树可见窗起点平移 `offset` 秒（嵌套 composition 局部时间 → 全局）。
fn shift_clip_starts(el: &mut DomElement, offset: f64) {
    if let DomElement::Div {
        data_start: Some(start),
        ..
    }
    | DomElement::Video {
        data_start: Some(start),
        ..
    } = el
    {
        *start += offset;
    }
    if let Some(children) = el.children_mut() {
        for child in children {
            shift_clip_starts(child, offset);
        }
    }
}

/// 收集子树全部元素 id（含根）。
fn collect_ids(el: &DomElement, out: &mut std::collections::HashSet<String>) {
    let id = el.id();
    if !id.is_empty() {
        out.insert(id.to_string());
    }
    for child in el.children() {
        collect_ids(child, out);
    }
}

/// 元素的 `data-composition-id`（非空）。
fn composition_id(el: &DomElement) -> Option<String> {
    el.html_attrs()
        .iter()
        .find(|(name, value)| name == hyperframes::attr::COMPOSITION_ID && !value.is_empty())
        .map(|(_, value)| value.clone())
}

/// 嵌套宿主：(宿主 id, 子文档 src, 起点秒, 宿主槽位时长, 子文档样式作用域选择器)。
type NestedHost = (String, String, f64, Option<f64>, String);

/// 收集子树里的嵌套 composition 宿主。
fn collect_hosts(el: &DomElement, out: &mut Vec<NestedHost>) {
    let attrs = el.html_attrs();
    let get = |key: &str| {
        attrs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    if let Some(src) = get(hyperframes::attr::COMPOSITION_SRC).filter(|src| !src.is_empty()) {
        let start = get(hyperframes::attr::START)
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(0.0);
        let duration =
            get(hyperframes::attr::DURATION).and_then(|value| value.trim().parse::<f64>().ok());
        // 子文档样式的作用域选择器：宿主的 composition id（hyperframes 同形），
        // 缺省按宿主元素 id。
        let scope = match get(hyperframes::attr::COMPOSITION_ID).filter(|id| !id.is_empty()) {
            Some(id) => format!(
                "[{}=\"{}\"]",
                hyperframes::attr::COMPOSITION_ID,
                id.replace('\\', "\\\\").replace('"', "\\\"")
            ),
            None => format!("#{}", el.id()),
        };
        out.push((el.id().to_string(), src.to_string(), start, duration, scope));
    }
    for child in el.children() {
        collect_hosts(child, out);
    }
}

fn find_element_mut<'a>(el: &'a mut DomElement, id: &str) -> Option<&'a mut DomElement> {
    if el.id() == id {
        return Some(el);
    }
    let children = el.children_mut()?;
    for child in children.iter_mut() {
        if let Some(hit) = find_element_mut(child, id) {
            return Some(hit);
        }
    }
    None
}

/// 评估 `code`，期望 JSON 字符串并解析回 `Value`。
fn eval_json_string(ctx: &EngineJsContext, code: &str) -> Result<Value> {
    let wrapped = format!("JSON.stringify({code})");
    let raw = ctx.eval_json(&wrapped)?;
    let text = raw
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("html: expected a JSON string from `{code}`"))?;
    Ok(serde_json::from_str(text)?)
}

/// 每帧 driver：首帧内嵌 HTML 标准层 + HyperFrames 扩展层，物化种子并执行全部页面
/// 脚本（init-once）。后续帧 = 虚拟 rAF 的一次 tick：`__ocSetClock(t)` +
/// 帧宿主 flush + 注册表 timeline 按幕锚点幂等 play（播放器语义）。
///
/// `<script type="module">` 走模块图装载（[`load_html_modules`]）：oxc 降级
/// 后的源码经 `__ocModuleSources` 注入，原位置以 `__ocRequire(key)` 占位。
/// 注意 html driver **不调** `__ocResetDistModules`——模块 exports 缓存在
/// dist 模块表闭包里跨帧保活，重跑
/// three 的定义体每帧 1.4MB 会拖垮整片渲染。
fn build_html_driver(
    scripts: &[HtmlScript],
    base_dir: &Path,
    seed: &Value,
    import_map: Option<&str>,
    src_rewrites: &std::collections::HashMap<String, String>,
    comp_offsets: &[(String, f64)],
) -> Result<String> {
    let mut body = String::new();
    let mut ext_idx = 0usize;
    let mut seen_src: Vec<&str> = Vec::new();
    // 文档 URL 面（G13）：location.href 的 file 形态——产物内联脚本的
    // `new URL('./public', location.href).pathname`（remotion_staticBase）
    // 与 webpack publicPath 都从这里推导。Windows 盘符路径归一正斜杠。
    let base_url_dir = format!(
        "file:///{}/",
        base_dir
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    // module 入口按文档序收集；require 占位语句与装载产物一一对应。
    let module_entries: Vec<(usize, &HtmlScript)> = scripts
        .iter()
        .enumerate()
        .filter(|(_, s)| s.module)
        .collect();
    let (module_sources, module_requires) =
        load_html_modules(&module_entries, base_dir, import_map)?;
    for (index, script) in scripts.iter().enumerate() {
        if script.module {
            let slot = module_entries
                .iter()
                .position(|(i, _)| *i == index)
                .and_then(|p| module_requires.get(p));
            if let Some(call) = slot {
                body.push_str(call);
                body.push('\n');
            }
            body.push_str("globalThis.__ocHtmlAfterScripts();\n");
            continue;
        }
        match (&script.src, &script.inline) {
            (Some(src), _) => {
                // 同一库脚本（宿主与子工程都引 gsap CDN）只估一次。
                if seen_src.contains(&src.as_str()) {
                    continue;
                }
                seen_src.push(src);
                // 撞车 id 改写过的子文档 src 脚本用改写文本（键=归一路径），
                // 其余照读原文。
                let code = match src_rewrites.get(src) {
                    Some(rewritten) => rewritten.clone(),
                    None => resolve_external(base_dir, src)?,
                };
                // external 只在首帧估一次（每帧重估会逐帧泄漏 gsap 的全局
                // 插件实例，整片渲染直接 V8 OOM）。但库在初始化时造的探测
                // 元素（gsap 的字体/样式嗅探）会占用合成 id 序，导致后续帧
                // 的 id 整体漂移。用 __ocExtPhase 把它们隔离到独立命名空间，
                // 主命名空间的 id 才两阶段一致。
                // document.currentScript 前置：webpack publicPath 推导读
                // `document.currentScript.src`（G12/路线 C' 的唯一引擎依赖
                // 面）。按 location.href 的目录归一成 file URL。
                let script_url = format!(
                    "{}{}",
                    base_url_dir,
                    src.replace('\\', "/").trim_start_matches("./")
                );
                // 库文本必须包 IIFE 并用形参遮蔽 `window`/`document`：库在
                // 全局 scope 求值时会把 `window.document` 捕进自己的顶层
                // （gsap 3.x 的 `var _win = window`），真浏览器宿主（web
                // wasm realm 与页面共享 globalThis）的这两个名字是原生
                // 访问器、换皮被 dom_api 有意跳过——gsap 的选择器查询就
                // 全打到宿主测试页，target not found 风暴（k3 条形图整段
                // 缺失）。face 经 `__ocWindow`/`__ocDocument` 注入（engine
                // 的 shim 宿主里两者与裸名同值，行为不变）；`globalThis`
                // 传真值，UMD 末尾的 `factory(globalThis)` 挂载不受影响。
                body.push_str(&format!(
                    "if (!globalThis.__ocExt{}) {{ globalThis.__ocExt{} = true; \
globalThis.__ocExtPhase = true;\nglobalThis.__ocHtmlSetCurrentScript({{ src: {}, tagName: 'SCRIPT', \
closest: function (sel) {{ return (globalThis.__ocDocument || document).querySelector(sel); }} }});\n\
(function (window, document, globalThis) {{\n{}\n}})(globalThis.__ocWindow || window, \
globalThis.__ocDocument || document, globalThis);\n\
globalThis.__ocExtPhase = false; }}\n",
                    ext_idx,
                    ext_idx,
                    serde_json::to_string(&script_url)?,
                    code
                ));
                body.push_str("globalThis.__ocHtmlAfterScripts();\n");
                ext_idx += 1;
            }
            (None, Some(code)) => {
                // 内联脚本的 currentScript：浏览器里是脚本元素本身，`src` 为空、
                // `closest` 沿祖先查找。driver 把脚本拍平成一个字符串，祖先树
                // 只在 document 里，按选择器返回首个命中（语料的用法是同 id 的
                // composition 根）。
                body.push_str(
                    "globalThis.__ocHtmlSetCurrentScript({ src: '', tagName: 'SCRIPT', \
closest: function (sel) { return document.querySelector(sel); } });\n",
                );
                // 作者脚本的 `document` 必须是合成文档。V8 shim 全局可直接重定义
                // `document`（html_std 的 defineProperty 成功），真浏览器宿主的
                // `document` 是 non-configurable 访问器——换皮被 catch 保留宿主
                // DOM，作者脚本就会查到宿主测试页而非种子树。与 dist 模块工厂
                // 的 `new Function(..., 'document')` 形参绑定同构：形参遮蔽宿主，
                // 两条宿主腿同语义。
                // @omp 提取期变换：标注的 for 包进 __ocOmpTake 守卫
                // （无标注/解析失败零改动，原文本直拼）。纯文本变换，引擎无关。
                body.push_str("(function(document){\n");
                body.push_str(&crate::script::omp::transform(code));
                body.push_str("\n})(globalThis.__ocDocument);\n");
                body.push_str("\nglobalThis.__ocHtmlAfterScripts();\n");
            }
            (None, None) => {}
        }
    }
    // HTML 标准层与 HyperFrames 扩展层原文直接拼（不进 format! 模板——
    // JS 花括号会被当占位符解析）；seed JSON 走独立插值。
    // 计数探针（临时诊断）：realm 无墙钟，只能数调用量。包 __write_style_value
    // 计数，每 5 帧向 __ocLogs 落一条（OC_TRACE_JSLOGS 时倒 stderr）。
    let trace_js = std::env::var_os("OC_TRACE_JS").is_some();
    let mut driver = String::new();
    driver.push_str(&format!("globalThis.__ocTraceJs = {trace_js};\n"));
    driver.push_str("var __ocHtmlInit = !globalThis.__ocHtmlPageInited;\n");
    driver.push_str("if (__ocHtmlInit) {\n");
    driver.push_str("\n;(function () {\n");
    // G13：文档 URL 面在任何文档脚本执行前就位（浏览器的 goto 语义）。
    // 填充入口收敛到标准层 `__ocHtmlSetLocationFace`：导航宿主（浏览器，
    // 见 `__ocHtmlLocationIsNav` 能力位）只进 `document.location` 合成面——
    // 直写 `globalThis.location.href` 会发起真实页面导航，页内渲染随即被
    // 打断（chromedriver 以 script timeout 收场）；shim 宿主直写 shim
    // location，语义与旧版一致。pathname 同步填目录形态（尾斜杠），
    // `location.pathname` 直接读者拿到与浏览器一致（带前导斜杠）的目录。
    let base_pathname = format!(
        "/{}",
        base_dir
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    driver.push_str(&format!(
        "    if (globalThis.__ocHtmlSetLocationFace) {{ globalThis.__ocHtmlSetLocationFace({href}, {path}); }}\n",
        href = serde_json::to_string(&format!("{}index.html", base_url_dir))?,
        path = serde_json::to_string(&base_pathname)?,
    ));
    driver.push_str("    globalThis.__ocHtmlResetFrame(");
    driver.push_str(&serde_json::to_string(seed)?);
    driver.push_str(");\n");
    if !module_sources.is_empty() {
        driver.push_str("    globalThis.__ocModuleSources = ");
        driver.push_str(&serde_json::to_string(&module_sources)?);
        driver.push_str(";\n");
    }
    let offsets: serde_json::Map<String, Value> = comp_offsets
        .iter()
        .map(|(id, offset)| (id.clone(), json!(offset)))
        .collect();
    driver.push_str("    globalThis.__ocCompOffsets = ");
    driver.push_str(&serde_json::to_string(&offsets)?);
    driver.push_str(";\n");
    driver.push_str(&body);
    driver.push_str("})();\n");
    driver.push_str("globalThis.__ocHtmlPageInited = true;\n");
    // init 段尾 = 渲染进程的「提取完成」：此后 appendChild/insertBefore/
    // removeChild 把宿主子树序列化上报（渲染 realm 不跑 __ocHtmlExtract）。
    driver.push_str("globalThis.__ocHtmlExtractDone = true;\n");
    driver.push_str("}\n");
    driver.push_str("if (!__ocHtmlInit) globalThis.__ocHtmlBeginFrame();\n");
    // driver_fn 全程时间戳（trace 模式）：profile 的 driver_fn span 与之对照。
    driver.push_str("if (globalThis.__ocTraceJs) globalThis.__ocDfT0 = __ocWallMs();\n");
    if trace_js {
        // 计数器安装一次；__write_style_value 是全部样式写入的唯一宿主出口
        // （html_std_api.js 的 writeStyle/setProperty 都经它）。
        driver.push_str("if (globalThis.__ocTraceJs && !globalThis.__ocProbeInstalled) { globalThis.__ocProbeInstalled = true; var __ocRawWrite = globalThis.__write_style_value; globalThis.__ocNWrite = 0; globalThis.__ocTrN = 0; globalThis.__write_style_value = function (id, k, v) { globalThis.__ocNWrite++; try { if (String(id) === 'thread' && globalThis.__ocTrN < 25) { globalThis.__ocTrN++; if (typeof __ocStderr === 'function') __ocStderr('[wtr-thread] #' + globalThis.__ocTrN + ' ' + k + '=' + String(v).slice(0, 90)); } } catch (e) {} return __ocRawWrite(id, k, v); }; }\n");
        driver.push_str("if (globalThis.__ocTraceJs && typeof globalThis.__ocNWrite === 'undefined') { globalThis.__ocNWrite = 0; globalThis.__ocNSeek = 0; }\n");
        // rAF flush 探针：逐回调墙钟计时（__ocWallMs 是宿主注入的测量出口，
        // 不进确定性）。gsap tick/页面 draw 全在 flush 的 batch 里——这个
        // 分解直接回答「每帧 JS 时间花在哪个回调」。
        driver.push_str("if (globalThis.__ocTraceJs && !globalThis.__ocRafProbe) { globalThis.__ocRafProbe = true; var __ocRawFlush = globalThis.__ocFlushRaf; globalThis.__ocFlushRaf = function () { var batch = globalThis.__ocRafQueue; globalThis.__ocRafQueue = []; var total = 0, parts = []; for (var i = 0; i < batch.length; i++) { var nm = String(batch[i].name || ('cb' + i)).slice(0, 20); var t0 = __ocWallMs(); try { batch[i](globalThis.__ocClockMs()); } catch (e) { if (typeof __ocStderr === 'function') __ocStderr('raf callback threw: ' + (e && e.stack || e)); } var dt = __ocWallMs() - t0; total += dt; var hit = false; for (var j = 0; j < parts.length; j++) if (parts[j][0] === nm) { parts[j][1] += dt; parts[j][2]++; hit = true; break; } if (!hit) parts.push([nm, dt, 1]); } var s = (globalThis.__ocRafStats = globalThis.__ocRafStats || []); s.push(total); if (s.length >= 30) { var sum = 0; for (var k = 0; k < s.length; k++) sum += s[k]; if (typeof __ocStderr === 'function') __ocStderr('[raf] 30f avg=' + (sum / s.length).toFixed(1) + 'ms last: ' + parts.map(function (p) { return p[0] + '=' + p[1].toFixed(1) + 'ms x' + p[2]; }).join(' ')); s.length = 0; } }; }\n");
        // beginFrame / ticker.wake 探针：driver_fn 265ms 的分段定位。
        driver.push_str("if (globalThis.__ocTraceJs && !globalThis.__ocBeginProbe) { globalThis.__ocBeginProbe = true; var __ocRawBegin = globalThis.__ocHtmlBeginFrame; globalThis.__ocHtmlBeginFrame = function () { var t0 = __ocWallMs(); var r = __ocRawBegin.apply(this, arguments); var dt = __ocWallMs() - t0; globalThis.__ocBeginN = (globalThis.__ocBeginN || 0) + 1; if (globalThis.__ocBeginN % 30 === 1 || dt > 20) { if (typeof __ocStderr === 'function') __ocStderr('[beginFrame] call#' + globalThis.__ocBeginN + ' dt=' + dt.toFixed(1) + 'ms'); } return r; }; }\n");
        driver.push_str("if (globalThis.__ocTraceJs && globalThis.gsap && !globalThis.__ocWakeProbe) { globalThis.__ocWakeProbe = true; var __ocRawWake = globalThis.gsap.ticker.wake; globalThis.gsap.ticker.wake = function () { var t0 = __ocWallMs(); var r = __ocRawWake.apply(this, arguments); var dt = __ocWallMs() - t0; globalThis.__ocWakeN = (globalThis.__ocWakeN || 0) + 1; if (globalThis.__ocWakeN % 30 === 1 || dt > 20) { if (typeof __ocStderr === 'function') __ocStderr('[wake] call#' + globalThis.__ocWakeN + ' dt=' + dt.toFixed(1) + 'ms'); } return r; }; }\n");
    }
    // @omp 对拍采样器（OC_OMP_VERIFY=1）：包装 Math.sin/cos/exp/hypot 与
    // Number.prototype.toFixed(3)，采真实调用参数域（大参数 sin 的
    // payne-hanek 归约、toFixed 的十进制舍入是 rayon 原生实现逐位对齐的
    // 关键面）。采样满后按批 dump 浮点十六进制位型到 stderr，Rust 侧
    // libm 同输入对比。只在测量分支安装，正常渲染零开销。
    driver.push_str(&format!(
        "globalThis.__ocOmpVerify = {};\n",
        std::env::var_os("OC_OMP_VERIFY").is_some()
    ));
    driver.push_str("if (globalThis.__ocOmpVerify && !globalThis.__ocOmpSampler) { globalThis.__ocOmpSampler = true; var __ocOmpS = (globalThis.__ocOmpSamples = { sin: [], cos: [], exp: [], hypot: [], fix: [] }); var __ocOmpCap = 1500; ['sin', 'cos', 'exp'].forEach(function (name) { var raw = Math[name]; var buf = __ocOmpS[name]; Math[name] = function (x) { var r = raw(x); if (buf.length < __ocOmpCap) { buf.push(x, r); } return r; }; }); var __ocRawH = Math.hypot; var __ocHbuf = __ocOmpS.hypot; Math.hypot = function (x, y) { var r = __ocRawH(x, y); if (__ocHbuf.length < __ocOmpCap * 3) { __ocHbuf.push(x, y, r); } return r; }; var __ocRawFix = Number.prototype.toFixed; Number.prototype.toFixed = function (d) { var r = __ocRawFix.apply(this, arguments); if (d === 3 && __ocOmpS.fix.length < __ocOmpCap * 2) { __ocOmpS.fix.push(this.valueOf(), r); } return r; }; }\n");
    driver.push_str("if (globalThis.__ocOmpVerify && globalThis.__ocOmpSamples && !globalThis.__ocOmpDumper) { globalThis.__ocOmpDumper = true; var __ocF64 = new Float64Array(1); var __ocU32 = new Uint32Array(__ocF64.buffer); globalThis.__ocOmpBits = function (v) { if (typeof v !== 'number' || !isFinite(v)) return String(v); __ocF64[0] = v; return __ocU32[1].toString(16) + '_' + __ocU32[0].toString(16); }; globalThis.__ocOmpDump = function () { var S = globalThis.__ocOmpSamples; var bits = globalThis.__ocOmpBits; ['sin', 'cos', 'exp'].forEach(function (name) { var buf = S[name]; for (var j = 0; j + 1 < buf.length; j += 2) { if (typeof __ocStderr === 'function') __ocStderr('[omp:' + name + '] ' + buf[j] + ' ' + bits(buf[j]) + ' ' + bits(buf[j + 1])); } S[name] = []; }); var hb = S.hypot; for (var j = 0; j + 2 < hb.length; j += 3) { if (typeof __ocStderr === 'function') __ocStderr('[omp:hypot] ' + hb[j] + ' ' + hb[j + 1] + ' ' + bits(hb[j]) + ' ' + bits(hb[j + 1]) + ' ' + bits(hb[j + 2])); } S.hypot = []; for (var j = 0; j + 1 < S.fix.length; j += 2) { if (typeof __ocStderr === 'function') __ocStderr('[omp:fix] ' + S.fix[j] + ' ' + S.fix[j + 1]); } S.fix = []; }; }\n");
    // 每帧段在 beginFrame 前检查采样是否已满，满则 dump（60 帧窗口的
    // 真实参数域足够覆盖 halftone 的相位滑动范围）。
    driver.push_str("if (globalThis.__ocOmpVerify && globalThis.__ocOmpSamples && globalThis.__ocOmpSamples.sin.length >= 1500 && globalThis.__ocOmpDump) { globalThis.__ocOmpDump(); }\n");
    // 每帧 = 虚拟 rAF 的一次 tick：钟到本帧时刻，realm 帧宿主紧随的 flush
    // 跑一次 gsap tick（dt=帧间隔），timeline 自然播放，onUpdate/tl.call
    // 自然越过触发（appendChild 类 DOM 生长与浏览器同语义）。
    // __ocSeekT 同步跟钟：putImageData 生成图键（html_api）与视频供帧对齐
    // （webgl_api）都读它。
    let time_expr = "(globalThis.ctx && globalThis.ctx.current ? globalThis.ctx.current.time : 0)";
    driver.push_str("(function () {\n");
    driver.push_str("    var __ocTime = ");
    driver.push_str(time_expr);
    driver.push_str(";\n");
    driver.push_str("    globalThis.__ocSetClock(__ocTime);\n");
    driver.push_str("    globalThis.__ocSeekT = __ocTime;\n");
    // hyperframes 播放器桥（每帧幂等）：页面自带 `__player.renderSeek(t)`
    // 时帧驱动交给它——CLI 采集同语义（seekCompositionTimeline 首选
    // renderSeek）。页面桥自管绘制（如 kujira 的 FILM.renderFrame(n)），
    // 与下面的 GSAP 注册表幂等 play 并存（允许 canvas + timeline 混用页）。
    driver.push_str("    (function () {\n");
    driver.push_str("        var __ocP = (typeof window === 'object' && window && window.__player) || null;\n");
    driver.push_str("        if (__ocP && typeof __ocP.renderSeek === 'function') { try { __ocP.renderSeek(__ocTime); } catch (e) { if (typeof __ocStderr === 'function') __ocStderr('[player] renderSeek threw: ' + (e && (e.stack || e))); } }\n");
    driver.push_str("    })();\n");
    // 播放器语义（每帧幂等）：注册表 timeline 按幕锚点交给自然播放。
    // 渲染进程的 realm 是全新重建（提取只传树 JSON，JS 状态不跨进程），
    // play 必须发生在渲染进程——挂在逐帧段覆盖 async 续体后到者
    // （init 后每帧只有 3 轮排空，act2 类 40 次 setTimeout 轮询跨多帧
    // 才落定，一次性调用会漏）。幕锚点=data-start（__ocCompOffsets）：
    // 浏览器端播放器「到幕起点才 play 该幕」→ gsap.delayedCall(at, play)，
    // 全部立即 play 会把后面的幕提前到 0。lagSmoothing(0)：虚拟钟一次
    // 可跨秒级 dt（首帧/中途起渲），gsap 默认把 >500ms 的 dt 拉回 33ms，
    // 动画落后钟 33ms×N 永不追上。ticker.wake() 每帧强制：gsap ticker 在
    // 感知不到活跃动画时 sleep（停 rAF 自续），sleep 间隙后偶发的大 dt
    // 直推会跳过中间时刻的 tl.call——每帧唤醒保证 tick 每帧恰好一次。
    // play 前做幕时钟对齐：async 链（fonts/fetch/setTimeout 轮询）在渲染
    // realm 跨帧落定，tl 进 __timelines 时钟可能已过幕起点 at，play() 从
    // 0 自然播会让整幕滞后 (钟-at)。对齐 = play 后 seek(钟-at)（回调不抑
    // 制：跨过的 tl.call 依序触发，appendChild 类 DOM 生长一次到位，与浏
    // 览器逐帧语义同终点）。中途起渲（首帧钟已 > at）同理。到点判定只看
    // 虚拟钟：跳帧渲染（`--frames 166,331`、抽帧 sweep）里 gsap 全局钟只
    // 走了两个 tick，`delayedCall(8.8, …)` 永不触发，该幕整段停在 t=0
    // （`Three commands` 标题不出现）。每帧 driver 都会进来，钟过 at 的
    // 下一次调用就地 play + seek 补上。
    driver.push_str("    if (!globalThis.__ocVtimePlayed) globalThis.__ocVtimePlayed = {};\n");
    driver.push_str("    if (globalThis.gsap) { if (!globalThis.__ocVtimeLag) { globalThis.__ocVtimeLag = true; try { globalThis.gsap.ticker.lagSmoothing(0); } catch (error) {} } try { globalThis.gsap.ticker.wake(); } catch (error) {} }\n");
    driver.push_str("    if (!globalThis.__ocSweepRegistries) globalThis.__ocSweepRegistries = function () {\n");
    driver.push_str(
        "        var reg = (typeof window === 'object' && window && window.__timelines) || {};\n",
    );
    driver.push_str("        var played = globalThis.__ocVtimePlayed;\n");
    driver.push_str("        var offs = globalThis.__ocCompOffsets || {};\n");
    driver.push_str("        var __ocNow = function () { return (globalThis.ctx && globalThis.ctx.current ? globalThis.ctx.current.time : 0); };\n");
    driver.push_str("        var __ocPlayAct = function (tl, at, id) {\n");
    driver.push_str("            try { tl.play(); } catch (error) {}\n");
    driver.push_str("            try { var late = __ocNow() - at; if (late > 0.0001 && typeof tl.seek === 'function') tl.seek(late, false); } catch (error) { if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') __ocStderr('[seek-err] ' + id + ' :: ' + (error && (error.stack || error.message || String(error)))); }\n");
    driver.push_str("            if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') { var __ocLate = __ocNow() - at; __ocStderr('[act-play] ' + id + ' now=' + __ocNow().toFixed(3) + ' late=' + __ocLate.toFixed(3) + ' tltime=' + (typeof tl.time === 'function' ? tl.time().toFixed(3) : '?')); }\n");
    driver.push_str("        };\n");
    driver.push_str("        for (var id in reg) {\n");
    driver.push_str("            if (played[id]) continue;\n");
    driver.push_str("            var tl = reg[id];\n");
    driver.push_str("            if (!tl || typeof tl.play !== 'function') continue;\n");
    driver.push_str("            var at = Number(offs[id]) || 0;\n");
    driver.push_str("            if (at > 0 && __ocNow() < at) continue;\n");
    driver.push_str("            played[id] = true;\n");
    driver.push_str("            if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') __ocStderr('[act] ' + id + ' at=' + at + ' now=' + __ocNow().toFixed(3));\n");
    driver.push_str("            __ocPlayAct(tl, at, id);\n");
    driver.push_str("        }\n");
    driver.push_str("        if (globalThis.__ocTraceJs && typeof __ocStderr === 'function') { var __regKeys = []; for (var rk in reg) __regKeys.push(rk); var __rootTl = reg['root']; __ocStderr('[tick] f=' + (globalThis.__ocNFrame || 0) + ' now=' + __ocNow().toFixed(3) + ' reg=[' + __regKeys.join(',') + '] rootTime=' + (__rootTl && typeof __rootTl.time === 'function' ? __rootTl.time().toFixed(3) : '?')); }\n");
    driver.push_str("    };\n");
    driver.push_str("    globalThis.__ocSweepRegistries();\n");
    driver.push_str("    if (globalThis.__ocTraceJs) { globalThis.__ocNFrame = (globalThis.__ocNFrame || 0) + 1; if (globalThis.__ocNFrame % 5 === 0) { (globalThis.__ocLogs = globalThis.__ocLogs || []).push('[jstrace] write5f=' + globalThis.__ocNWrite + ' t=' + Math.round(__ocTime * 1000)); globalThis.__ocNWrite = 0; } }\n");
    driver.push_str("    if (globalThis.__ocTraceJs && globalThis.__ocDfT0) { var __dfdt = __ocWallMs() - globalThis.__ocDfT0; globalThis.__ocDfN = (globalThis.__ocDfN || 0) + 1; globalThis.__ocDfSum = (globalThis.__ocDfSum || 0) + __dfdt; if (globalThis.__ocDfN % 30 === 0) { if (typeof __ocStderr === 'function') __ocStderr('[driver] 30f avg=' + (globalThis.__ocDfSum / globalThis.__ocDfN).toFixed(1) + 'ms'); globalThis.__ocDfN = 0; globalThis.__ocDfSum = 0; } }\n");
    driver.push_str("})();");
    Ok(driver)
}

/// 模块图装载：`<script type="module">` 的入口逐个 BFS——每模块过 oxc
/// 降级（import → `__ocRequire`、export → `module.exports`，dist 通道同一
/// 前端），`import.meta` 替换为按模块 key 构造的对象字面量。窄语料：liquid
/// 只用 `import.meta.url` 取模块相对资产；classic 语境里 `import.meta` 是
/// early SyntaxError，必须替换（将来要全量 import.meta 语义再上 oxc VisitMut）。
/// specifier 解析：importmap 命中 → 相对 base_dir 目标；`./`/`../` 相对 →
/// 自模块 key 所在目录；其余（内建/远程）留给运行时 resolveSpec 或报错。
fn load_html_modules(
    entries: &[(usize, &HtmlScript)],
    base_dir: &Path,
    import_map: Option<&str>,
) -> Result<(serde_json::Map<String, Value>, Vec<String>)> {
    let mut mapped: HashMap<String, String> = HashMap::new();
    if let Some(json) = import_map
        && let Ok(v) = serde_json::from_str::<Value>(json)
        && let Some(imports) = v.get("imports").and_then(|i| i.as_object())
    {
        for (k, val) in imports {
            if let Some(t) = val.as_str() {
                mapped.insert(k.clone(), t.to_string());
            }
        }
    }
    let mut require_stmts: Vec<String> = Vec::new();
    let mut queue: std::collections::VecDeque<(String, String)> = std::collections::VecDeque::new();
    for (slot, (_, script)) in entries.iter().enumerate() {
        let (key, source) = match &script.src {
            Some(src) => (module_key(src), resolve_external(base_dir, src)?),
            None => (
                format!("__inline_module_{slot}.mjs"),
                script.inline.clone().unwrap_or_default(),
            ),
        };
        require_stmts.push(format!(
            "globalThis.__ocRequire({});",
            serde_json::to_string(&key)?
        ));
        queue.push_back((key, source));
    }
    // 产物的 require 保留原始 specifier（"three"、"./x.js"）；运行时
    // resolveSpec 的 sources 键是文件路径——第二遍重写为解析后的键，两边
    // 才接得上（oxc codegen 双引号形态，替换前后串正好对应）。
    let mut raw: HashMap<String, String> = HashMap::new();
    let mut deps: HashMap<String, Vec<(String, Option<String>)>> = HashMap::new();
    let mut async_set: std::collections::HashSet<String> = std::collections::HashSet::new();
    while let Some((key, source)) = queue.pop_front() {
        if raw.contains_key(&key) {
            continue;
        }
        let transformed = opencat_core::parse::module_transform::transform(&source)?;
        let mut edges = Vec::new();
        for spec in &transformed.requires {
            let target = resolve_module_spec(spec, &key, &mapped);
            let next_key = target.as_ref().map(|t| module_key(t));
            if let Some(t) = target {
                let next_key = module_key(&t);
                let text = resolve_external(base_dir, &t)
                    .with_context(|| format!("html: module `{spec}` (from `{key}`)"))?;
                queue.push_back((next_key, text));
            }
            edges.push((spec.clone(), next_key));
        }
        if transformed.has_tla {
            async_set.insert(key.clone());
        }
        raw.insert(key.clone(), transformed.code);
        deps.insert(key, edges);
    }
    loop {
        let mut changed = false;
        for (key, edges) in &deps {
            if async_set.contains(key) {
                continue;
            }
            if edges
                .iter()
                .any(|(_, t)| t.as_ref().is_some_and(|k| async_set.contains(k)))
            {
                async_set.insert(key.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut sources: serde_json::Map<String, Value> = serde_json::Map::new();
    for (key, code) in &raw {
        let meta_url = serde_json::to_string(key)?;
        let mut code = code.replace("import.meta", &format!("({{ url: {meta_url} }})"));
        for (spec, target) in &deps[key] {
            let req_key = target.clone().unwrap_or_else(|| spec.clone());
            let from = format!("__ocRequire(\"{spec}\")");
            let to = if async_set.contains(&req_key) {
                format!("(await __ocRequireAsync(\"{req_key}\"))")
            } else {
                format!("__ocRequire(\"{req_key}\")")
            };
            code = code.replace(&from, &to);
        }
        if async_set.contains(key) {
            let key_json = serde_json::to_string(key)?;
            code = format!(
                "(globalThis.__ocModuleDone = globalThis.__ocModuleDone || {{}})[{key_json}] = (async () => {{\n{code}\n}})().catch(function (e) {{ if (typeof __ocStderr === 'function') __ocStderr('oc-tla: ' + (e && e.message)); }});"
            );
        }
        sources.insert(key.clone(), Value::String(code));
    }
    Ok((sources, require_stmts))
}

/// spec → 文件目标（相对 base_dir 的路径）：importmap 命中优先（three →
/// ./node_modules/...），否则相对 from 模块目录。远程与非相对内建返回
/// None（运行时 resolveSpec 兜底）。
fn resolve_module_spec(
    spec: &str,
    from_key: &str,
    mapped: &HashMap<String, String>,
) -> Option<String> {
    let spec = spec.trim();
    if !spec.starts_with('.') {
        if let Some(t) = mapped.get(spec) {
            return Some(t.clone());
        }
        let mut best: Option<(usize, String)> = None;
        for (k, v) in mapped {
            if !k.ends_with('/') {
                continue;
            }
            let Some(rest) = spec.strip_prefix(k.as_str()) else {
                continue;
            };
            if best.as_ref().map_or(true, |(len, _)| k.len() > *len) {
                best = Some((k.len(), format!("{v}{rest}")));
            }
        }
        return best.map(|(_, t)| t);
    }
    let dir = match from_key.rfind('/') {
        Some(p) => &from_key[..p],
        None => "",
    };
    Some(if dir.is_empty() {
        spec.to_string()
    } else {
        format!("{dir}/{spec}")
    })
}

/// 路径 → 模块 key：POSIX 分隔、`./`/`../` 归一。dist 模块表的 resolveSpec
/// 以 `__ocModuleSources` 键直接命中，key 稳定性即缓存命中的前提。
fn module_key(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let posix = path.replace('\\', "/");
    for seg in posix.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}
