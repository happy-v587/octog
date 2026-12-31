// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Evidence collection. Every result line names its matrix row, scenario and clause, and
//! every assertion prints its own PASS or FAIL so that a reader never infers an outcome
//! from an exit code alone. Lines are written as they are recorded: if the driver dies
//! mid-run, the evidence file still shows every scenario it got through.

use std::io::Write;
use std::path::Path;

#[derive(Debug, Default)]
pub struct Evidence {
    pub passed: usize,
    pub failed: usize,
    file: Option<std::fs::File>,
}

impl Evidence {
    /// Opens the evidence file for writing when `path` is given.
    pub fn open(path: Option<&Path>) -> Self {
        let file = path.and_then(|path| match std::fs::File::create(path) {
            Ok(file) => Some(file),
            Err(error) => {
                eprintln!("could not create evidence file {}: {error}", path.display());
                None
            }
        });
        Self {
            passed: 0,
            failed: 0,
            file,
        }
    }

    fn push(&mut self, line: String) {
        println!("{line}");
        if let Some(file) = self.file.as_mut() {
            let _ = writeln!(file, "{line}");
            let _ = file.flush();
        }
    }

    pub fn header(&mut self, key: &str, value: &str) {
        self.push(format!("ENV {key}={value}"));
    }

    pub fn result(&mut self, row: &str, scenario: &str, clause: &str, outcome: &str, reason: &str) {
        let reason = if reason.is_empty() {
            String::new()
        } else {
            format!(" reason={reason}")
        };
        self.push(format!(
            "RESULT row={row} scenario={scenario} clause={clause} outcome={outcome}{reason}"
        ));
    }

    pub fn note(&mut self, row: &str, scenario: &str, key: &str, value: &str) {
        self.push(format!("NOTE row={row} scenario={scenario} {key}={value}"));
    }

    pub fn assert(&mut self, scenario: &str, name: &str, holds: bool, observed: &str) {
        if holds {
            self.passed += 1;
            self.push(format!("ASSERT PASS scenario={scenario} {name}"));
        } else {
            self.failed += 1;
            self.push(format!(
                "ASSERT FAIL scenario={scenario} {name} observed={observed}"
            ));
        }
    }

    pub fn summary(&self) -> String {
        format!("SUMMARY passed={} failed={}", self.passed, self.failed)
    }

    /// Writes the summary line.
    pub fn finish(&mut self) {
        let summary = self.summary();
        self.push(summary);
    }
}
