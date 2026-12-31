// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Evidence collection. Every result line names its matrix row, scenario and clause, and
//! every assertion prints its own PASS or FAIL so that a reader never infers an outcome
//! from an exit code alone.

#[derive(Debug, Default)]
pub struct Evidence {
    pub lines: Vec<String>,
    pub passed: usize,
    pub failed: usize,
}

impl Evidence {
    pub fn header(&mut self, key: &str, value: &str) {
        self.lines.push(format!("ENV {key}={value}"));
    }

    pub fn result(&mut self, row: &str, scenario: &str, clause: &str, outcome: &str, reason: &str) {
        let reason = if reason.is_empty() {
            String::new()
        } else {
            format!(" reason={reason}")
        };
        self.lines.push(format!(
            "RESULT row={row} scenario={scenario} clause={clause} outcome={outcome}{reason}"
        ));
    }

    pub fn note(&mut self, row: &str, scenario: &str, key: &str, value: &str) {
        self.lines
            .push(format!("NOTE row={row} scenario={scenario} {key}={value}"));
    }

    pub fn assert(&mut self, scenario: &str, name: &str, holds: bool, observed: &str) {
        if holds {
            self.passed += 1;
            self.lines
                .push(format!("ASSERT PASS scenario={scenario} {name}"));
        } else {
            self.failed += 1;
            self.lines.push(format!(
                "ASSERT FAIL scenario={scenario} {name} observed={observed}"
            ));
        }
    }

    pub fn summary(&self) -> String {
        format!("SUMMARY passed={} failed={}", self.passed, self.failed)
    }

    /// Prints the evidence to standard output and, when `path` is given, appends the same
    /// lines to that file so that a CI job can upload them.
    pub fn print(&self, path: Option<&std::path::Path>) {
        for line in &self.lines {
            println!("{line}");
        }
        println!("{}", self.summary());
        if let Some(path) = path {
            let mut text = self.lines.join("\n");
            text.push_str(&format!("\n{}\n", self.summary()));
            if let Err(error) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| std::io::Write::write_all(&mut file, text.as_bytes()))
            {
                eprintln!("could not write evidence file {}: {error}", path.display());
            }
        }
    }
}
