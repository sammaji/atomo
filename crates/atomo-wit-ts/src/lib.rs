//! TypeScript types generated from the WIT packages in `wit/`. The crate's
//! tests regenerate `packages/sdk/src/wit/` and fail when it was stale.
//!
//! WIT→TS tooling (jco) targets component bindings; ours describe the same
//! shapes as they travel over the SDK's JSON RPC transport, so this is a
//! small in-house generator over `wit-parser`. Output: one file per package
//! in `packages/sdk/src/wit/` (`core.ts`, `host.ts`, …) and `index.ts`,
//! re-exported from `@atomo/sdk` as the `wit` namespace. Types only: nothing
//! is emitted at runtime.
//!
//! | WIT | TypeScript |
//! |---|---|
//! | package `atomo:core` | file `core.ts`, `wit.core` |
//! | interface `types` | `export declare namespace types { … }` |
//! | type names (`fs-error`) | PascalCase (`FsError`) |
//! | fields, functions, params, flags (`max-width`, `%list`) | camelCase (`maxWidth`, `list`) |
//! | `record` | `interface` |
//! | `enum` | union of the case names as written (`"file" \| "directory"`) |
//! | `variant` | `{ tag: "case-name"; val: T } \| { tag: "no-payload" }` |
//! | `flags` | `interface { hidden?: boolean; … }` |
//! | `option<T>` | `T \| undefined` (`option<option<T>>`: `{ tag: "some"; val: T } \| { tag: "none" }`) |
//! | `result<T, E>` | `Result<T, E>` = `{ tag: "ok"; val: T } \| { tag: "err"; val: E }` (`_` → `void`) |
//! | `list<u8>` / `list<T>` / `tuple<…>` | `Uint8Array` / `T[]` / `[A, B]` |
//! | integers (incl. `u64`/`s64`), floats | `number` (JSON transport: exact up to 2^53) |
//! | `char`, `string` | `string` |
//! | `resource r` | opaque handle `R = ResourceHandle<"pkg/iface.r">`, methods in `RMethods`, constructor and statics in `RStatics` |
//! | `own<r>` / `borrow<r>` | `R` |
//! | `use` | `export type X = other.iface.X` |
//! | functions of an interface | `interface <Iface>` with one method each |
//! | `world` | a comment listing its imports and exports |

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use wit_parser::{
    Docs, Function, FunctionKind, Handle, InterfaceId, PackageId, Resolve, Type, TypeDefKind,
    TypeId, TypeOwner, WorldItem,
};

/// Write `files` into `out`, rewriting only those that differ, and delete
/// `.ts` files there that are no longer generated. Returns the names of the
/// files that changed (written or removed).
pub fn write_dir(out: &Path, files: &[(String, String)]) -> std::io::Result<Vec<String>> {
    std::fs::create_dir_all(out)?;
    let mut changed = Vec::new();
    for (name, text) in files {
        let path = out.join(name);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&path, text)?;
            changed.push(name.clone());
        }
    }
    let wanted: BTreeSet<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    for entry in std::fs::read_dir(out)?.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".ts") && !wanted.contains(name.as_str()) {
            std::fs::remove_file(entry.path())?;
            changed.push(name);
        }
    }
    Ok(changed)
}

/// Subdirectories of `dir`, sorted.
fn subdirs(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    Ok(dirs)
}

fn has_wit_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|e| e.path().extension().is_some_and(|x| x == "wit"))
    })
}

/// Parse every package directory under `wit` (each a package; `use`s
/// resolve once their dependencies are pushed) and generate the files. A
/// directory without `.wit` files holds older package versions
/// (`wit/0.1/host`) that current packages may still `use`: they are parsed
/// but not emitted.
pub fn generate_dir(wit: &Path) -> Result<Vec<(String, String)>, String> {
    let mut pending = Vec::new();
    for dir in subdirs(wit)? {
        if has_wit_files(&dir) {
            pending.push(dir);
        } else {
            pending.extend(subdirs(&dir)?);
        }
    }
    let mut resolve = Resolve::default();
    // Dependency order without a manifest: retry until nothing progresses.
    while !pending.is_empty() {
        let before = pending.len();
        let mut next = Vec::new();
        let mut last_err = None;
        for dir in std::mem::take(&mut pending) {
            let mut attempt = resolve.clone();
            match attempt.push_dir(&dir) {
                Ok(_) => resolve = attempt,
                Err(e) => {
                    last_err = Some(format!("{e:#}"));
                    next.push(dir);
                }
            }
        }
        if let Some(e) = last_err.filter(|_| next.len() == before) {
            return Err(e);
        }
        pending = next;
    }
    Ok(generate(&resolve))
}

/// One file per package (`<name>.ts`) plus `index.ts`. When several
/// versions of a package are loaded, only the newest is emitted: references
/// to an older one (`use atomo:host/blobs@0.1.0`) name types whose shapes
/// did not change.
pub fn generate(resolve: &Resolve) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut index = String::from(INDEX_HEADER);
    let mut names = Vec::new();
    let newest = |pkg: PackageId| {
        let name = &resolve.packages[pkg].name;
        resolve.packages.iter().all(|(_, other)| {
            other.name.namespace != name.namespace
                || other.name.name != name.name
                || other.name.version <= name.version
        })
    };
    for pkg in resolve.topological_packages() {
        if !newest(pkg) {
            continue;
        }
        let gen = Gen {
            resolve,
            pkg,
            imports: BTreeSet::new(),
            helpers: BTreeSet::new(),
        };
        let name = resolve.packages[pkg].name.name.clone();
        files.push((format!("{name}.ts"), gen.package()));
        names.push(name);
    }
    for n in &names {
        writeln!(index, "export type * as {} from \"./{n}\";", camel(n)).unwrap();
    }
    files.push(("index.ts".into(), index));
    files
}

const INDEX_HEADER: &str = r#"// Generated from `wit/` by `cargo test -p atomo-wit-ts`. Do not edit.
//
// The public plugin API's types (WIT packages 0.x, "proposed") as they
// travel over the SDK's JSON transport. Conventions:
// - one file and namespace per package (`wit.core`), one `namespace` per
//   interface (`wit.core.types.Entry`);
// - type names PascalCase; fields, functions, parameters and flags camelCase;
// - record → interface; enum → union of its case names as written in WIT;
// - variant → `{ tag: "case-name"; val: T }` (no `val` without payload);
// - flags → `{ name?: boolean }`; option<T> → `T | undefined`;
// - result<T, E> → `Result<T, E>`; list<u8> → `Uint8Array`; list<T> → `T[]`;
// - every integer (u64/s64 included) and float → `number`: values travel as
//   JSON, so 64-bit integers are exact only up to 2^53;
// - resource → an opaque `ResourceHandle` (methods in `<Name>Methods`,
//   constructor and statics in `<Name>Statics`); own/borrow → the handle;
// - an interface's functions → `interface <InterfaceName>`.

/** `result<T, E>` of WIT. */
export type Result<T, E> = { tag: "ok"; val: T } | { tag: "err"; val: E };

/** An opaque handle to a WIT resource owned by the other side. */
export type ResourceHandle<Name extends string> = { readonly __resource: Name };

"#;

struct Gen<'a> {
    resolve: &'a Resolve,
    pkg: PackageId,
    /// Other packages referenced (by name).
    imports: BTreeSet<String>,
    /// `Result` / `ResourceHandle` from index.ts.
    helpers: BTreeSet<&'static str>,
}

/// `fs-error` → `FsError`.
pub fn pascal(name: &str) -> String {
    name.trim_start_matches('%')
        .split('-')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect::<String>())
                .unwrap_or_default()
        })
        .collect()
}

/// `max-width` → `maxWidth`.
pub fn camel(name: &str) -> String {
    let p = pascal(name);
    let mut c = p.chars();
    c.next()
        .map(|f| f.to_lowercase().chain(c).collect())
        .unwrap_or_default()
}

fn docs(out: &mut String, docs: &Docs, indent: &str) {
    let Some(text) = docs.contents.as_deref().map(str::trim_end) else {
        return;
    };
    if text.is_empty() {
        return;
    }
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() == 1 {
        writeln!(out, "{indent}/** {} */", lines[0].replace("*/", "*\\/")).unwrap();
        return;
    }
    writeln!(out, "{indent}/**").unwrap();
    for l in lines {
        let l = l.replace("*/", "*\\/");
        if l.is_empty() {
            writeln!(out, "{indent} *").unwrap();
        } else {
            writeln!(out, "{indent} * {l}").unwrap();
        }
    }
    writeln!(out, "{indent} */").unwrap();
}

impl Gen<'_> {
    fn package(mut self) -> String {
        let r = self.resolve;
        let pkg = &r.packages[self.pkg];
        let mut body = String::new();
        for (name, &iface) in &pkg.interfaces {
            self.interface(&mut body, name, iface);
        }
        for (name, &world) in &pkg.worlds {
            let w = &r.worlds[world];
            writeln!(body).unwrap();
            writeln!(body, "// world {name}").unwrap();
            for l in w.docs.contents.as_deref().unwrap_or("").trim_end().lines() {
                writeln!(body, "//   {l}").unwrap();
            }
            for (dir, items) in [("import", &w.imports), ("export", &w.exports)] {
                for (key, item) in items {
                    let what = match item {
                        WorldItem::Interface { id, .. } => {
                            r.id_of(*id).unwrap_or_else(|| r.name_world_key(key))
                        }
                        WorldItem::Function(f) => format!("func {}", f.name),
                        WorldItem::Type { id, .. } => {
                            format!("type {}", r.types[*id].name.as_deref().unwrap_or("_"))
                        }
                    };
                    writeln!(body, "//   {dir} {what}").unwrap();
                }
            }
        }
        let mut out = format!(
            "// Generated from `wit/` by `cargo test -p atomo-wit-ts`. Do not edit.\n// {} (\"proposed\")\n",
            pkg.name
        );
        if let Some(d) = pkg.docs.contents.as_deref() {
            for l in d.trim_end().lines() {
                writeln!(out, "// {l}").unwrap();
            }
        }
        out.push('\n');
        if !self.helpers.is_empty() {
            let h: Vec<&str> = self.helpers.iter().copied().collect();
            writeln!(out, "import type {{ {} }} from \"./index\";", h.join(", ")).unwrap();
        }
        for p in &self.imports {
            writeln!(out, "import type * as {} from \"./{p}\";", camel(p)).unwrap();
        }
        if !self.helpers.is_empty() || !self.imports.is_empty() {
            out.push('\n');
        }
        out.push_str(body.trim_start_matches('\n'));
        out
    }

    fn interface(&mut self, out: &mut String, name: &str, id: InterfaceId) {
        let r = self.resolve;
        let iface = &r.interfaces[id];
        writeln!(out).unwrap();
        docs(out, &iface.docs, "");
        writeln!(out, "export declare namespace {} {{", camel(name)).unwrap();
        let ind = "  ";
        for (tname, &tid) in &iface.types {
            let def = &r.types[tid];
            let ty = pascal(tname);
            match &def.kind {
                // `use` (or an alias of a type owned elsewhere).
                TypeDefKind::Type(Type::Id(other))
                    if r.types[*other].owner != TypeOwner::Interface(id) =>
                {
                    docs(out, &def.docs, ind);
                    writeln!(out, "{ind}export type {ty} = {};", self.named(*other, id)).unwrap();
                }
                TypeDefKind::Record(rec) => {
                    docs(out, &def.docs, ind);
                    writeln!(out, "{ind}export interface {ty} {{").unwrap();
                    for f in &rec.fields {
                        docs(out, &f.docs, "    ");
                        let t = self.ty(&f.ty, id);
                        let opt = if self.is_option(&f.ty) { "?" } else { "" };
                        writeln!(out, "    {}{opt}: {t};", camel(&f.name)).unwrap();
                    }
                    writeln!(out, "{ind}}}").unwrap();
                }
                TypeDefKind::Flags(fl) => {
                    docs(out, &def.docs, ind);
                    writeln!(out, "{ind}export interface {ty} {{").unwrap();
                    for f in &fl.flags {
                        docs(out, &f.docs, "    ");
                        writeln!(out, "    {}?: boolean;", camel(&f.name)).unwrap();
                    }
                    writeln!(out, "{ind}}}").unwrap();
                }
                TypeDefKind::Enum(e) => {
                    docs(out, &def.docs, ind);
                    let cases: Vec<String> =
                        e.cases.iter().map(|c| format!("\"{}\"", c.name)).collect();
                    writeln!(out, "{ind}export type {ty} = {};", cases.join(" | ")).unwrap();
                }
                TypeDefKind::Variant(v) => {
                    docs(out, &def.docs, ind);
                    writeln!(out, "{ind}export type {ty} =").unwrap();
                    let n = v.cases.len();
                    for (i, c) in v.cases.iter().enumerate() {
                        docs(out, &c.docs, "    ");
                        let end = if i + 1 == n { ";" } else { "" };
                        match &c.ty {
                            Some(t) => {
                                let t = self.ty(t, id);
                                writeln!(out, "    | {{ tag: \"{}\"; val: {t} }}{end}", c.name)
                            }
                            None => writeln!(out, "    | {{ tag: \"{}\" }}{end}", c.name),
                        }
                        .unwrap();
                    }
                }
                TypeDefKind::Resource => {
                    self.helpers.insert("ResourceHandle");
                    docs(out, &def.docs, ind);
                    let pkg = &r.packages[self.pkg].name;
                    writeln!(
                        out,
                        "{ind}export type {ty} = ResourceHandle<\"{}:{}/{name}.{tname}\">;",
                        pkg.namespace, pkg.name
                    )
                    .unwrap();
                    self.resource_methods(out, &ty, tid, id);
                }
                _ => {
                    docs(out, &def.docs, ind);
                    let t = self.kind(&def.kind, id);
                    writeln!(out, "{ind}export type {ty} = {t};").unwrap();
                }
            }
        }
        let free: Vec<&Function> = iface
            .functions
            .values()
            .filter(|f| {
                matches!(
                    f.kind,
                    FunctionKind::Freestanding | FunctionKind::AsyncFreestanding
                )
            })
            .collect();
        if !free.is_empty() {
            let mut fname = pascal(name);
            if iface.types.keys().any(|t| pascal(t) == fname) {
                fname.push_str("Functions");
            }
            let pkg = &r.packages[self.pkg].name;
            writeln!(
                out,
                "{ind}/** The functions of `{}:{}/{name}`. */",
                pkg.namespace, pkg.name
            )
            .unwrap();
            writeln!(out, "{ind}export interface {fname} {{").unwrap();
            for f in free {
                self.function(out, f, f.item_name(), id);
            }
            writeln!(out, "{ind}}}").unwrap();
        }
        writeln!(out, "}}").unwrap();
    }

    fn resource_methods(&mut self, out: &mut String, ty: &str, res: TypeId, iface: InterfaceId) {
        let functions = &self.resolve.interfaces[iface].functions;
        for (suffix, statics) in [("Methods", false), ("Statics", true)] {
            let fs: Vec<&Function> = functions
                .values()
                .filter(|f| match f.kind {
                    FunctionKind::Method(r) | FunctionKind::AsyncMethod(r) => !statics && r == res,
                    FunctionKind::Static(r)
                    | FunctionKind::AsyncStatic(r)
                    | FunctionKind::Constructor(r) => statics && r == res,
                    _ => false,
                })
                .collect();
            if fs.is_empty() {
                continue;
            }
            writeln!(out, "  export interface {ty}{suffix} {{").unwrap();
            for f in fs {
                let name = match f.kind {
                    FunctionKind::Constructor(_) => "create",
                    _ => f.item_name(),
                };
                self.function(out, f, name, iface);
            }
            writeln!(out, "  }}").unwrap();
        }
    }

    fn function(&mut self, out: &mut String, f: &Function, name: &str, iface: InterfaceId) {
        docs(out, &f.docs, "    ");
        let skip = usize::from(matches!(
            f.kind,
            FunctionKind::Method(_) | FunctionKind::AsyncMethod(_)
        ));
        let params: Vec<String> = f.params[skip..]
            .iter()
            .map(|p| format!("{}: {}", camel(&p.name), self.ty(&p.ty, iface)))
            .collect();
        let mut ret = f
            .result
            .as_ref()
            .map_or_else(|| "void".to_owned(), |t| self.ty(t, iface));
        if matches!(
            f.kind,
            FunctionKind::AsyncFreestanding
                | FunctionKind::AsyncMethod(_)
                | FunctionKind::AsyncStatic(_)
        ) {
            ret = format!("Promise<{ret}>");
        }
        writeln!(out, "    {}({}): {ret};", camel(name), params.join(", ")).unwrap();
    }

    fn is_option(&self, t: &Type) -> bool {
        matches!(t, Type::Id(id) if matches!(self.resolve.types[*id].kind, TypeDefKind::Option(_)) && self.resolve.types[*id].name.is_none())
    }

    /// A reference to a named type from interface `from`.
    fn named(&mut self, id: TypeId, from: InterfaceId) -> String {
        let r = self.resolve;
        let def = &r.types[id];
        let name = pascal(def.name.as_deref().unwrap_or("_"));
        let TypeOwner::Interface(owner) = def.owner else {
            return name;
        };
        if owner == from {
            return name;
        }
        let o = &r.interfaces[owner];
        let iname = camel(o.name.as_deref().unwrap_or("_"));
        match o.package {
            Some(p) if p != self.pkg => {
                let pname = r.packages[p].name.name.clone();
                let qualified = format!("{}.{iname}.{name}", camel(&pname));
                self.imports.insert(pname);
                qualified
            }
            _ => format!("{iname}.{name}"),
        }
    }

    fn ty(&mut self, t: &Type, from: InterfaceId) -> String {
        match t {
            Type::Bool => "boolean".into(),
            Type::U8
            | Type::U16
            | Type::U32
            | Type::U64
            | Type::S8
            | Type::S16
            | Type::S32
            | Type::S64
            | Type::F32
            | Type::F64 => "number".into(),
            Type::Char | Type::String => "string".into(),
            Type::ErrorContext => "unknown".into(),
            Type::Id(id) => {
                if self.resolve.types[*id].name.is_some() {
                    self.named(*id, from)
                } else {
                    let kind = self.resolve.types[*id].kind.clone();
                    self.kind(&kind, from)
                }
            }
        }
    }

    fn kind(&mut self, k: &TypeDefKind, from: InterfaceId) -> String {
        match k {
            TypeDefKind::Type(t) => self.ty(t, from),
            TypeDefKind::List(Type::U8) => "Uint8Array".into(),
            TypeDefKind::List(t) | TypeDefKind::FixedLengthList(t, _) => {
                let inner = self.ty(t, from);
                if inner.contains(' ') {
                    format!("Array<{inner}>")
                } else {
                    format!("{inner}[]")
                }
            }
            TypeDefKind::Map(k, v) => {
                format!("Array<[{}, {}]>", self.ty(k, from), self.ty(v, from))
            }
            TypeDefKind::Tuple(t) => {
                let items: Vec<String> = t.types.iter().map(|t| self.ty(t, from)).collect();
                format!("[{}]", items.join(", "))
            }
            TypeDefKind::Option(t) => {
                let inner = self.ty(t, from);
                if self.is_option(t) {
                    format!("{{ tag: \"some\"; val: {inner} }} | {{ tag: \"none\" }}")
                } else {
                    format!("{inner} | undefined")
                }
            }
            TypeDefKind::Result(res) => {
                self.helpers.insert("Result");
                let ok = res
                    .ok
                    .as_ref()
                    .map_or_else(|| "void".into(), |t| self.ty(t, from));
                let err = res
                    .err
                    .as_ref()
                    .map_or_else(|| "void".into(), |t| self.ty(t, from));
                format!("Result<{ok}, {err}>")
            }
            TypeDefKind::Handle(Handle::Own(id) | Handle::Borrow(id)) => self.named(*id, from),
            TypeDefKind::Future(t) => format!(
                "Promise<{}>",
                t.as_ref()
                    .map_or_else(|| "void".into(), |t| self.ty(t, from))
            ),
            TypeDefKind::Stream(t) => format!(
                "AsyncIterable<{}>",
                t.as_ref()
                    .map_or_else(|| "void".into(), |t| self.ty(t, from))
            ),
            // Named kinds reached anonymously cannot happen in a resolved package.
            _ => "unknown".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(pascal("fs-error"), "FsError");
        assert_eq!(camel("max-width"), "maxWidth");
        assert_eq!(camel("%list"), "list");
        assert_eq!(camel("symlink-target"), "symlinkTarget");
    }

    #[test]
    fn mapping_of_a_small_package() {
        let mut r = Resolve::default();
        r.push_str(
            "t.wit",
            r#"package t:demo@0.1.0;
            /// Things.
            interface things {
              enum mode { read-only, read-write }
              flags caps { server-side-copy, watch }
              variant shape { none, circle(f32), named(tuple<string, u64>) }
              record item { item-name: string, size: option<u64>, data: list<u8>, tags: list<string> }
              resource cursor { next: func(max: u32) -> result<list<item>, shape>; }
              open: func(%flags: caps) -> result<cursor>;
              nested: func() -> option<option<mode>>;
            }"#,
        )
        .unwrap();
        let files = generate(&r);
        let demo = &files.iter().find(|(n, _)| n == "demo.ts").unwrap().1;
        for want in [
            "import type { ResourceHandle, Result } from \"./index\";",
            "/** Things. */",
            "export declare namespace things {",
            "export type Mode = \"read-only\" | \"read-write\";",
            "serverSideCopy?: boolean;",
            "| { tag: \"none\" }",
            "| { tag: \"circle\"; val: number }",
            "| { tag: \"named\"; val: [string, number] };",
            "itemName: string;",
            "size?: number | undefined;",
            "data: Uint8Array;",
            "tags: string[];",
            "export type Cursor = ResourceHandle<\"t:demo/things.cursor\">;",
            "export interface CursorMethods {",
            "next(max: number): Result<Item[], Shape>;",
            "export interface Things {",
            "open(flags: Caps): Result<Cursor, void>;",
            "nested(): { tag: \"some\"; val: Mode | undefined } | { tag: \"none\" };",
        ] {
            assert!(demo.contains(want), "missing `{want}` in:\n{demo}");
        }
        let index = &files.iter().find(|(n, _)| n == "index.ts").unwrap().1;
        assert!(index.contains("export type * as demo from \"./demo\";"));
    }

    /// Regenerates `packages/sdk/src/wit/` and fails if what was committed
    /// differed, so a stale copy never passes CI unnoticed.
    #[test]
    fn committed_sdk_types_are_current() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let out = root.join("packages/sdk/src/wit");
        let files = generate_dir(&root.join("wit")).unwrap();
        assert!(files.len() >= 5, "expected a file per package");
        let stale = write_dir(&out, &files).unwrap();
        assert!(
            stale.is_empty(),
            "regenerated {} in {}; commit the result",
            stale.join(", "),
            out.display()
        );
    }
}
