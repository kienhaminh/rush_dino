//! Embeds the built browser workspace (`web/dist`) into the server.
//!
//! A checkout without a build embeds nothing; the web listener then answers
//! asset requests with 404 unless `web.assets_dir` points at a build.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let web = manifest.join("../../web");
    let dist = web.join("dist");
    // Watching `web/` while `dist/` is absent lets a later `bun run build` trigger a rebuild.
    let watched = if dist.is_dir() { &dist } else { &web };
    if watched.exists() {
        println!("cargo:rerun-if-changed={}", watched.display());
    }
    println!("cargo:rerun-if-changed=build.rs");

    let mut files = Vec::new();
    if dist.is_dir() {
        collect(&dist, &dist, &mut files);
    }
    files.sort();

    let mut out = String::from("pub(crate) static EMBEDDED_ASSETS: &[(&str, &[u8])] = &[\n");
    for (route, path) in &files {
        out.push_str(&format!(
            "    ({route:?}, include_bytes!({:?})),\n",
            path.display().to_string()
        ));
    }
    out.push_str("];\n");
    let target = PathBuf::from(env::var_os("OUT_DIR").expect("out dir")).join("web_assets.rs");
    if fs::read_to_string(&target).ok().as_deref() != Some(out.as_str()) {
        fs::write(target, out).expect("write web_assets.rs");
    }
}

fn collect(root: &Path, dir: &Path, files: &mut Vec<(String, PathBuf)>) {
    let entries = fs::read_dir(dir).expect("read web/dist");
    for entry in entries {
        let path = entry.expect("dist entry").path();
        if path.is_dir() {
            collect(root, &path, files);
        } else if path.is_file() {
            let relative = path.strip_prefix(root).expect("inside dist");
            let route = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let absolute = path.canonicalize().expect("canonical asset path");
            files.push((format!("/{route}"), absolute));
        }
    }
}
