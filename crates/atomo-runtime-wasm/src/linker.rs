//! Linkers per world: the world's own imports and the minimal WASI subset.

use wasmtime::component::{HasSelf, Linker, ResourceTable};

use crate::check::World;
use crate::store::StoreData;

/// The linker for a world: exactly its imports, plus the deny-by-default
/// WASI subset `wasm32-wasip2` std may need. Anything not linked here cannot
/// be imported, which is what makes a world a permission set.
pub fn linker(engine: &wasmtime::Engine, world: World) -> wasmtime::Result<Linker<StoreData>> {
    let mut l: Linker<StoreData> = Linker::new(engine);
    use crate::bindings::{container, container01, provider, thumbnailer};
    type D = HasSelf<StoreData>;
    match world {
        World::Thumbnailer => {
            thumbnailer::Thumbnailer::add_to_linker::<StoreData, D>(&mut l, |d| d)?
        }
        World::ContainerProvider01 => {
            container01::ContainerProvider::add_to_linker::<StoreData, D>(&mut l, |d| d)?
        }
        World::ContainerProvider => {
            container::ContainerProvider::add_to_linker::<StoreData, D>(&mut l, |d| d)?
        }
        World::VfsProvider => provider::VfsProvider::add_to_linker::<StoreData, D>(&mut l, |d| d)?,
    }
    add_wasi_std(&mut l)?;
    Ok(l)
}

/// `check::WASI_STD`, nothing more: no filesystem, sockets or WASI HTTP.
fn add_wasi_std(l: &mut Linker<StoreData>) -> wasmtime::Result<()> {
    use wasmtime_wasi::cli::WasiCli;
    use wasmtime_wasi::clocks::WasiClocks;
    use wasmtime_wasi::p2::bindings::{cli, clocks, random, sync};
    use wasmtime_wasi::random::WasiRandom;

    struct HasIo;
    impl wasmtime::component::HasData for HasIo {
        type Data<'a> = &'a mut ResourceTable;
    }
    wasmtime_wasi_io_error(l)?;
    sync::io::poll::add_to_linker::<StoreData, HasIo>(l, |t| &mut t.table)?;
    sync::io::streams::add_to_linker::<StoreData, HasIo>(l, |t| &mut t.table)?;
    clocks::wall_clock::add_to_linker::<StoreData, WasiClocks>(l, |t| {
        wasmtime_wasi::clocks::WasiClocksView::clocks(t)
    })?;
    clocks::monotonic_clock::add_to_linker::<StoreData, WasiClocks>(l, |t| {
        wasmtime_wasi::clocks::WasiClocksView::clocks(t)
    })?;
    random::random::add_to_linker::<StoreData, WasiRandom>(l, |t| t.wasi.random())?;
    random::insecure::add_to_linker::<StoreData, WasiRandom>(l, |t| t.wasi.random())?;
    random::insecure_seed::add_to_linker::<StoreData, WasiRandom>(l, |t| t.wasi.random())?;
    fn cli(t: &mut StoreData) -> wasmtime_wasi::cli::WasiCliCtxView<'_> {
        wasmtime_wasi::cli::WasiCliView::cli(t)
    }
    cli::exit::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    cli::environment::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    cli::stdin::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    cli::stdout::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    cli::stderr::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    cli::terminal_input::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    cli::terminal_output::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    cli::terminal_stdin::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    cli::terminal_stdout::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    cli::terminal_stderr::add_to_linker::<StoreData, WasiCli>(l, cli)?;
    Ok(())
}

fn wasmtime_wasi_io_error(l: &mut Linker<StoreData>) -> wasmtime::Result<()> {
    struct HasIo;
    impl wasmtime::component::HasData for HasIo {
        type Data<'a> = &'a mut ResourceTable;
    }
    wasmtime_wasi::p2::bindings::io::error::add_to_linker::<StoreData, HasIo>(l, |t| &mut t.table)
}
