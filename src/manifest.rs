//! Which files make up a module, as the build manifest says.
//!
//! A module used to be one file, so its `module` line was enough to find it.
//! `module-part ccx.build src/build/cache.ccx` splits one over several: the parts
//! are compiled as if appended to the module's own file, which is why they share
//! its private names and its imports and may write no `import` of their own. Only
//! the manifest records that. The parts repeat the `module` line, but so do the
//! per-platform alternatives of one module, and those do not see each other.

use openidea_plugin::host;

/// The files each manifest at the project root lists for `module`, as absolute
/// paths: the module's own file, then its parts in the order they are appended.
///
/// Manifest paths are relative to the directory `ccx build` runs in, which is the
/// project root; a manifest elsewhere gives no way to tell what its paths mean.
pub(crate) fn registered(project: &host::Project, module: &str) -> Vec<Vec<String>> {
    let (Ok(root), Ok(manifests)) = (project.root(), project.find_files("*.ccx", 16)) else {
        return Vec::new();
    };
    let root = root.trim_end_matches('/');
    manifests
        .iter()
        .filter_map(|path| project.read_file(path).ok())
        .map(|text| {
            files_of(&text, module)
                .into_iter()
                .map(|path| format!("{root}/{}", path.trim_start_matches("./")))
                .collect::<Vec<_>>()
        })
        .filter(|files| !files.is_empty())
        .collect()
}

/// The paths `manifest` lists for `module`: its `module` line first, wherever the
/// `module-part` lines stand. Empty when the module is not registered, and for a
/// module source, whose `module a.b;` line has no path.
fn files_of<'a>(manifest: &'a str, module: &str) -> Vec<&'a str> {
    let mut own = None;
    let mut parts = Vec::new();
    for line in manifest.lines() {
        // `directive name path`; the path is the rest of the line.
        let Some((directive, rest)) = line.trim().split_once([' ', '\t']) else {
            continue;
        };
        let Some((name, path)) = rest.trim_start().split_once([' ', '\t']) else {
            continue;
        };
        if name != module {
            continue;
        }
        match directive {
            "module" => own = Some(path.trim_start()),
            "module-part" => parts.push(path.trim_start()),
            _ => {}
        }
    }
    own.map(|own| std::iter::once(own).chain(parts).collect()).unwrap_or_default()
}

#[cfg(test)]
#[path = "manifest_test.rs"]
mod tests;
