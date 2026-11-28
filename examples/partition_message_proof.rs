//! Native developer measurement harness. Enable `dev-proofs` to build it.

#[cfg(not(target_arch = "wasm32"))]
#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    std::process::exit(flare_im_core_engine::run_partition_message_proof().await);
}

#[cfg(target_arch = "wasm32")]
fn main() {}
