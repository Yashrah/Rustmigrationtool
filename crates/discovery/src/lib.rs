//! Discovery: static analysis of a source checkout into the discovery
//! document that Planning reads. One analyzer per source language, all
//! built on tree-sitter, all reporting through `report`.

pub mod ecma;
pub mod fs;
pub mod python;
pub mod report;
mod syntax;
pub mod text;

use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Language {
    Python,
    /// JavaScript and TypeScript, analyzed together.
    Ecma,
}

impl Language {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "python" => Some(Language::Python),
            "javascript" | "typescript" => Some(Language::Ecma),
            _ => None,
        }
    }

    /// The language with the most source files in the checkout.
    pub fn detect(repo: &Path) -> Self {
        let python = fs::source_files(repo, &["py"], &[]).len();
        let ecma = fs::source_files(repo, ecma::EXTENSIONS, ecma::SKIP_DIRS).len();
        if ecma > python { Language::Ecma } else { Language::Python }
    }
}

pub fn analyze(repo: &Path, language: Language) -> report::Analysis {
    match language {
        Language::Python => python::analyze(repo),
        Language::Ecma => ecma::analyze(repo),
    }
}
