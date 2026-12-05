//! Loose-ends ledger: parse an agent's final message for work it left undone,
//! then make `git worktree remove` refuse while any are open.
//!
//! Why this is different from every competitor: Air/parallel-code require the
//! agent to *publish* loose ends over MCP (`finish_items_publish`) — so it only
//! works for MCP-capable agents. COGMINT owns the PTY stream of all 20+
//! harnesses and can read the agent's own final message, so the safety net is
//! protocol-free and works for every CLI.

/// Markers that introduce a list of remaining work inside a final message.
const SECTION_MARKERS: &[&str] = &[
    "remaining",
    "loose end",
    "next step",
    "not done",
    "left to do",
    "follow-up",
    "follow up",
    "todo",
    "still need",
    "outstanding",
    "unfinished",
];

/// Extracts loose ends from an agent's final message.
/// Returns at most 10 deduplicated, trimmed, capped lines. Never invents:
/// an empty message yields an empty list.
pub fn extract_loose_ends(final_text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut in_section = false;

    for raw in final_text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_lowercase();

        // Is this line a list item (bullet or numbered)?
        let is_list = line.starts_with("- ")
            || line.starts_with("* ")
            || line.starts_with("• ")
            || line.starts_with("- [")
            || line.starts_with("* [")
            || is_numbered(line);

        // Non-list lines toggle the "remaining work" section: a heading that
        // names remaining work opens it, anything else closes it.
        if !is_list {
            in_section = SECTION_MARKERS.iter().any(|m| lower.contains(m));
            continue;
        }

        // Content without the leading bullet.
        let content = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("• "))
            .or_else(|| line.strip_prefix("- [ ]"))
            .or_else(|| line.strip_prefix("* [ ]"))
            .unwrap_or(line)
            .trim();

        // 1) Explicit TODO/FIXME marker anywhere in the item.
        if starts_with_todo(&content.to_lowercase()) {
            push(&mut out, content);
            continue;
        }
        // 2) Unchecked markdown task.
        if line.starts_with("- [ ]") || line.starts_with("* [ ]") {
            push(&mut out, content);
            continue;
        }
        // 3) Any list item inside a "remaining work" section.
        if in_section {
            let stripped = content
                .trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ')')
                .trim();
            push(&mut out, stripped);
        }
    }
    out
}

fn starts_with_todo(lower: &str) -> bool {
    ["todo:", "todo ", "fixme:", "fixme ", "xxx:", "hack:"]
        .iter()
        .any(|p| lower.starts_with(p))
}

fn is_numbered(s: &str) -> bool {
    let mut seen_digit = false;
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            seen_digit = true;
        } else if seen_digit && (ch == '.' || ch == ')') {
            return true;
        } else {
            return false;
        }
    }
    false
}

fn push(out: &mut Vec<String>, text: &str) {
    let cleaned = text.trim().trim_start_matches(['-', '*', '•', ' ']).trim();
    let cleaned = cleaned.trim_end_matches(['.', ',', ';']).trim();
    if cleaned.is_empty() || cleaned.len() < 4 {
        return;
    }
    let capped = if cleaned.chars().count() > 200 {
        cleaned.chars().take(200).collect::<String>() + "…"
    } else {
        cleaned.to_string()
    };
    if out.len() >= 10 {
        return;
    }
    if !out.iter().any(|e| e == &capped) {
        out.push(capped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unchecked_markdown_tasks_are_loose_ends() {
        let msg = "Done with the refactor.\n- [x] extract helper\n- [ ] add tests for the error path\n- [ ] update the changelog";
        let ends = extract_loose_ends(msg);
        assert_eq!(ends.len(), 2);
        assert!(ends[0].contains("add tests"));
        assert!(ends[1].contains("changelog"));
    }

    #[test]
    fn test_todo_fixme_lines() {
        let msg = "All set.\n- TODO: wire the retry backoff\n- FIXME: flaky integration test";
        let ends = extract_loose_ends(msg);
        assert_eq!(ends.len(), 2);
    }

    #[test]
    fn test_remaining_section_lists() {
        let msg = "Refactor shipped.\n\nRemaining work:\n- add metrics\n- write migration guide\n\nDone: parser";
        let ends = extract_loose_ends(msg);
        assert_eq!(ends, vec!["add metrics".to_string(), "write migration guide".to_string()]);
    }

    #[test]
    fn test_clean_final_message_has_no_loose_ends() {
        let msg = "Everything is done and tested. The PR is ready for review.";
        assert!(extract_loose_ends(msg).is_empty());
    }

    #[test]
    fn test_empty_and_garbage_are_safe() {
        assert!(extract_loose_ends("").is_empty());
        assert!(extract_loose_ends("🎉").is_empty());
    }

    #[test]
    fn test_caps_and_dedupes() {
        let long = "x".repeat(500);
        let msg = format!("- [ ] {long}\n- [ ] {long}");
        let ends = extract_loose_ends(&msg);
        assert_eq!(ends.len(), 1);
        assert!(ends[0].chars().count() <= 201);
    }
}