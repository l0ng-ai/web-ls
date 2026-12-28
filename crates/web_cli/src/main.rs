//! `web-ls --stdio`: the TypeScript language server with support for stylesheets and markup.

use std::process::ExitCode;

use tsrs_cli::{lsp, signals};
use web_ls::WebExtension;

#[global_allocator]
static GLOBAL: mimalloc_safe::MiMalloc = mimalloc_safe::MiMalloc;

/// Returns the calling thread's freed memory to the system.
fn collect(force: bool) {
    unsafe extern "C" {
        fn mi_collect(force: bool);
    }
    // SAFETY: collects the calling thread's heap; no arguments to get wrong.
    unsafe { mi_collect(force) };
}

fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    tsrs_core::allocator::init_mimalloc();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version") {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    tsrs_core::memsplit::set_heap_hooks(Default::default, collect);
    signals::notify_interrupts();
    let status = signals::run_with_signals(512 << 20, 101, move |ctx| {
        lsp::run_lsp_with_extension(ctx, &args, Some(WebExtension::new()))
    });
    ExitCode::from(status as u8)
}
