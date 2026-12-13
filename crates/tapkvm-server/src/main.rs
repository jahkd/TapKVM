//! `tapkvm-server`: everything lives in the library (src/lib.rs).

fn main() -> anyhow::Result<()> {
    tapkvm_server::main_entry()
}
