//! Small text helpers shared by the commands. Output is plain ASCII.

use std::borrow::Cow;
use std::fmt::Write as _;

use briareu_core::api::{
    LastStep, OrchestrationState, Totals, WorkerCounts, WorkerFailure, WorkerFailureReason,
    WorkerHint,
};
use briareu_core::event::TokenUsage;

/// The first line of `text`, cut to `max` characters (`...` marks a cut).
pub fn one_line(text: &str, max: usize) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let line = line.trim();
    let multi_line = text.trim().lines().count() > 1;
    let mut chars = line.chars();
    let head: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() || multi_line {
        format!("{head}...")
    } else {
        head
    }
}

/// `1234567` as `1,234,567`.
pub fn number(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Sizes as the labels of binary and large files read them, in parity with the frontend's
/// `formatFileSize`: "1 byte", "512 bytes", "2.1 KB", "4.2 MB", "1.5 GB" (units of 1024, one
/// decimal, ties rounded up). A value that would round up to 1024.0 of a unit moves to the next
/// unit; GB is the last unit.
pub fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return if bytes == 1 {
            "1 byte".to_owned()
        } else {
            format!("{bytes} bytes")
        };
    }
    let mut divisor: u128 = 1024;
    for unit in ["KB", "MB", "GB"] {
        // Tenths of the unit, rounded half up, in integers so no float error can differ.
        let tenths = (u128::from(bytes) * 10 + divisor / 2) / divisor;
        if unit == "GB" || tenths < 10_240 {
            return format!("{}.{} {unit}", tenths / 10, tenths % 10);
        }
        divisor *= 1024;
    }
    unreachable!("the GB iteration always returns")
}

/// `in 1,234 / out 56`.
pub fn tokens(usage: &TokenUsage) -> String {
    format!("in {} / out {}", number(usage.input), number(usage.output))
}

/// `read 9,000 / write 0`.
pub fn cache(usage: &TokenUsage) -> String {
    format!(
        "read {} / write {}",
        number(usage.cache_read),
        number(usage.cache_write)
    )
}

fn dollars(value: f64) -> String {
    format!("${value:.4}")
}

/// A worker's cost: `-` when unknown, `(est.)` while it is not the provider's final number.
pub fn worker_cost(cost: Option<f64>, is_final: bool) -> String {
    match cost {
        None => "-".to_owned(),
        Some(value) if is_final => dollars(value),
        Some(value) => format!("{} (est.)", dollars(value)),
    }
}

/// An orchestration's total cost, marked when it is an estimate or a lower bound.
pub fn total_cost(totals: &Totals) -> String {
    let Some(value) = totals.cost_usd else {
        return "-".to_owned();
    };
    let mut text = dollars(value);
    match (totals.cost_is_estimate, totals.cost_partial) {
        (true, true) => text.push_str(" (est., partial)"),
        (true, false) => text.push_str(" (est.)"),
        (false, true) => text.push_str(" (partial)"),
        (false, false) => {}
    }
    text
}

/// An orchestration's total tokens, marked when some count is not confirmed by the provider.
pub fn total_tokens(totals: &Totals) -> String {
    let text = tokens(&totals.usage);
    if totals.usage_is_estimate {
        format!("{text} (est.)")
    } else {
        text
    }
}

/// `2 succeeded, 1 failed`, only the states that have workers.
pub fn counts(counts: &WorkerCounts) -> String {
    let parts: Vec<String> = [
        ("queued", counts.queued),
        ("starting", counts.starting),
        ("running", counts.running),
        ("waiting", counts.waiting),
        ("succeeded", counts.succeeded),
        ("failed", counts.failed),
        ("cancelled", counts.cancelled),
        ("interrupted", counts.interrupted),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(name, count)| format!("{count} {name}"))
    .collect();
    if parts.is_empty() {
        "no workers".to_owned()
    } else {
        parts.join(", ")
    }
}

pub const fn orchestration_state(state: OrchestrationState) -> &'static str {
    match state {
        OrchestrationState::Running => "running",
        OrchestrationState::Finished => "finished",
    }
}

/// `exit_nonzero: the agent exited with code 3`.
pub fn failure(failure: &WorkerFailure) -> String {
    match &failure.message {
        Some(message) => format!("{}: {message}", failure.reason),
        None => failure.reason.to_string(),
    }
}

/// What to do about the failures that have a known way out (the guard, the sandbox and the
/// agent CLI's version), or `None`.
pub const fn failure_advice(failure: &WorkerFailure) -> Option<&'static str> {
    match failure.reason {
        WorkerFailureReason::GuardBypassed => Some(
            "Briareu's git guard did not see a command, so the worker was stopped; read its log with `briareu log <worker id>`, then run the work again",
        ),
        WorkerFailureReason::SandboxUnavailable => Some(
            "skipping permission prompts needs Claude Code's sandbox (bubblewrap and socat on Linux); install it, or run again without bypass_permissions",
        ),
        WorkerFailureReason::CliTooOld => Some("update the agent CLI (Claude Code) and run again"),
        _ => None,
    }
}

/// The advice some failures come with.
pub fn hint(hint: &WorkerHint) -> String {
    match hint {
        WorkerHint::InstallCli => {
            "install the agent CLI, or pass --claude-program with its path".to_owned()
        }
        WorkerHint::LogIn => "the agent CLI probably needs a login; run it once by hand".to_owned(),
        WorkerHint::MayStillBeRunning { pid } => {
            format!("process {pid} may still be running; check it by hand")
        }
    }
}

/// What a worker did last, on one line.
pub fn last_step(step: &LastStep) -> String {
    match step {
        LastStep::Message { text } => format!("said: {}", one_line(text, 100)),
        LastStep::Command { command } => format!("$ {}", one_line(command, 100)),
        LastStep::ToolCall { tool, target } => format!("{tool} {}", one_line(target, 100))
            .trim_end()
            .to_owned(),
    }
}

/// Unix milliseconds as `2026-11-07 21:30:05 UTC`.
pub fn timestamp(ms: u64) -> String {
    let (year, month, day) = civil_from_days(ms / 86_400_000);
    let clock = clock(ms);
    format!("{year:04}-{month:02}-{day:02} {} UTC", &clock[..8])
}

/// Unix milliseconds as `21:30:05.123` (UTC).
pub fn clock(ms: u64) -> String {
    let in_day = ms % 86_400_000;
    let (seconds, millis) = (in_day / 1000, in_day % 1000);
    format!(
        "{:02}:{:02}:{:02}.{millis:03}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// Unix milliseconds as `21:30 UTC`.
pub fn hour_minute(ms: u64) -> String {
    format!("{} UTC", &clock(ms)[..5])
}

/// Days since 1970-01-01 to (year, month, day) in the proleptic Gregorian calendar.
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

/// `1m 05s` / `12.3s` / `450ms`.
pub fn duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{}.{}s", ms / 1000, ms % 1000 / 100)
    } else {
        format!("{}m {:02}s", ms / 60_000, ms / 1000 % 60)
    }
}

/// Text for the terminal. Agent output, tool results, file names from git and file contents
/// are untrusted: a control character (other than newline and tab), a C1 control or a Unicode
/// bidirectional override could move the cursor, rewrite earlier lines, set the clipboard (OSC
/// 52) or disguise text. They are shown escaped as `\u{1b}` instead. JSON output needs none of
/// this: serde_json escapes control characters itself.
pub fn terminal_safe(text: &str) -> Cow<'_, str> {
    if !text.chars().any(needs_escape) {
        return Cow::Borrowed(text);
    }
    let mut safe = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if needs_escape(c) {
            // Writing to a String cannot fail.
            let _ = write!(safe, "\\u{{{:x}}}", u32::from(c));
        } else {
            safe.push(c);
        }
    }
    Cow::Owned(safe)
}

fn needs_escape(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hour_and_minute_are_utc() {
        // 2026-11-14 21:05:09 UTC.
        assert_eq!(hour_minute(1_794_690_309_000), "21:05 UTC");
    }

    #[test]
    fn terminal_safe_escapes_controls_and_bidi_overrides_only() {
        assert!(matches!(
            terminal_safe("plain text\twith tab\nand newline"),
            Cow::Borrowed(_)
        ));
        assert_eq!(terminal_safe("a\u{1b}[2Jb"), "a\\u{1b}[2Jb");
        assert_eq!(
            terminal_safe("x\u{1b}]52;c;AAA\u{7}y"),
            "x\\u{1b}]52;c;AAA\\u{7}y"
        );
        assert_eq!(terminal_safe("over\rwrite"), "over\\u{d}write");
        assert_eq!(terminal_safe("c1\u{9b}31m"), "c1\\u{9b}31m");
        assert_eq!(terminal_safe("txt\u{202e}gpj.exe"), "txt\\u{202e}gpj.exe");
        assert_eq!(terminal_safe("acentuação · 日本"), "acentuação · 日本");
    }

    fn totals(cost: Option<f64>, usage_est: bool, cost_est: bool, partial: bool) -> Totals {
        Totals {
            usage: TokenUsage::default(),
            cost_usd: cost,
            usage_is_estimate: usage_est,
            cost_is_estimate: cost_est,
            cost_partial: partial,
        }
    }

    #[test]
    fn total_cost_marks_estimates_and_lower_bounds_separately() {
        assert_eq!(
            total_cost(&totals(Some(0.5), true, false, false)),
            "$0.5000"
        );
        assert_eq!(
            total_cost(&totals(Some(0.5), false, true, false)),
            "$0.5000 (est.)"
        );
        assert_eq!(
            total_cost(&totals(Some(0.5), false, false, true)),
            "$0.5000 (partial)"
        );
        assert_eq!(
            total_cost(&totals(Some(0.5), false, true, true)),
            "$0.5000 (est., partial)"
        );
        assert_eq!(total_cost(&totals(None, false, false, true)), "-");
    }

    #[test]
    fn total_tokens_are_marked_only_when_unconfirmed() {
        assert!(!total_tokens(&totals(None, false, true, true)).contains("est."));
        assert!(total_tokens(&totals(None, true, false, false)).ends_with("(est.)"));
    }

    #[test]
    fn the_guard_sandbox_and_version_failures_come_with_advice() {
        let failure = |reason| WorkerFailure {
            reason,
            message: None,
        };

        for reason in [
            WorkerFailureReason::GuardBypassed,
            WorkerFailureReason::SandboxUnavailable,
            WorkerFailureReason::CliTooOld,
        ] {
            assert!(failure_advice(&failure(reason)).is_some(), "{reason}");
        }
        assert!(failure_advice(&failure(WorkerFailureReason::ExitNonzero)).is_none());
        assert!(
            failure_advice(&failure(WorkerFailureReason::SandboxUnavailable))
                .is_some_and(|text| text.contains("bubblewrap and socat"))
        );
    }

    #[test]
    fn numbers_get_thousands_separators() {
        assert_eq!(number(0), "0");
        assert_eq!(number(999), "999");
        assert_eq!(number(1000), "1,000");
        assert_eq!(number(1_234_567), "1,234,567");
    }

    #[test]
    fn one_line_keeps_the_first_line_and_marks_cuts() {
        assert_eq!(one_line("short", 10), "short");
        assert_eq!(one_line("first\nsecond", 10), "first...");
        assert_eq!(one_line("abcdefghij", 4), "abcd...");
        assert_eq!(one_line("", 4), "");
    }

    #[test]
    fn timestamps_are_utc() {
        // 2026-11-07 21:30:05.123 UTC
        let ms = 1_794_087_005_123;
        assert_eq!(timestamp(ms), "2026-11-07 21:30:05 UTC");
        assert_eq!(clock(ms), "21:30:05.123");
        assert_eq!(timestamp(0), "1970-01-01 00:00:00 UTC");
        // 2024-02-29 (leap day)
        assert_eq!(timestamp(1_709_164_800_000), "2024-02-29 00:00:00 UTC");
    }

    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(size(10), "10 bytes");
        assert_eq!(size(2150), "2.1 KB");
        assert_eq!(size(4_400_000), "4.2 MB");
    }

    #[test]
    fn sizes_cover_the_unit_boundaries() {
        assert_eq!(size(0), "0 bytes");
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(2), "2 bytes");
        assert_eq!(size(1023), "1023 bytes");
        assert_eq!(size(1024), "1.0 KB");
        assert_eq!(size(1280), "1.3 KB");
        assert_eq!(size(1_048_524), "1023.9 KB");
        assert_eq!(size(1_048_525), "1.0 MB");
        assert_eq!(size(1_048_575), "1.0 MB");
        assert_eq!(size(1_048_576), "1.0 MB");
        assert_eq!(size(1_073_689_395), "1023.9 MB");
        assert_eq!(size(1_073_689_396), "1.0 GB");
        assert_eq!(size(1_073_741_823), "1.0 GB");
        assert_eq!(size(1_073_741_824), "1.0 GB");
        assert_eq!(size(1_610_612_736), "1.5 GB");
        assert_eq!(size(1024 * 1024 * 1024 * 2048), "2048.0 GB");
        assert_eq!(size(u64::MAX), "17179869184.0 GB");
    }

    #[test]
    fn durations_are_short() {
        assert_eq!(duration(450), "450ms");
        assert_eq!(duration(12_345), "12.3s");
        assert_eq!(duration(65_000), "1m 05s");
    }

    #[test]
    fn estimates_are_marked() {
        assert_eq!(worker_cost(None, false), "-");
        assert_eq!(worker_cost(Some(0.5), true), "$0.5000");
        assert_eq!(worker_cost(Some(0.5), false), "$0.5000 (est.)");
    }
}
