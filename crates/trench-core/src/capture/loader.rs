pub fn resolve_target_to_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("empty target input".to_string());
    }
    Ok(trimmed.to_string())
}

pub fn stabilization_script() -> &'static str {
    "window.scrollTo(0, 0);"
}
