#[tokio::main]
async fn main() -> anyhow::Result<()> {
    mikrotik_network::server::run().await
}
