use std::time::Duration;

/// Format a duration as a human-readable string (e.g. `42ms`, `3.7s`, `2m 5.0s`).
pub fn format_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 60 {
        format!(
            "{}m {:.1}s",
            secs / 60,
            (secs % 60) as f64 + d.subsec_millis() as f64 / 1000.0
        )
    } else if secs > 0 {
        format!("{:.1}s", d.as_secs_f64())
    } else {
        format!("{}ms", d.as_millis())
    }
}

/// Format a byte count as a human-readable string (e.g. `1.50 GB`, `320.00 MB`).
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.2} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}
