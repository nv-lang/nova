//! Errors reported by both single-unit and split C emission.

#[derive(Debug)]
pub enum EmissionError {
    Diagnostic(Box<crate::diag::Diagnostic>),
    Message(String),
}

impl From<String> for EmissionError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl std::fmt::Display for EmissionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Diagnostic(diagnostic) => write!(f, "{diagnostic}"),
            Self::Message(message) => f.write_str(message),
        }
    }
}

impl EmissionError {
    pub fn render_with_map(&self, source_map: &crate::diag::SourceMap) -> String {
        match self {
            Self::Diagnostic(diagnostic) => diagnostic.render_with_map(source_map),
            Self::Message(message) => format!("codegen error: {message}"),
        }
    }
}
