// Feed the desktop contract suite directly from the registered tool schemas.
fn main() -> serde_json::Result<()> {
    serde_json::to_writer(std::io::stdout().lock(), &humhum_mcp::list_tools())
}
