//! HELIOS server binary entry point.

#[tokio::main]
async fn main() {
    println!("helios-server {}", env!("CARGO_PKG_VERSION"));
}
