use std::path::{Path, PathBuf};

use crate::error::BrainError;
use crate::fs_util::{read_string, replace_item, write_atomic};

/// `MemoryFiles`: `PROFILE.md` and `CONTEXT.md`, the user's long-lived memory.
#[derive(Debug, Clone)]
pub struct MemoryFiles {
    directory: PathBuf,
}

fn is_horizontal_whitespace(c: char) -> bool {
    c == '\t' || (c.is_whitespace() && !matches!(c, '\u{000A}'..='\u{000D}' | '\u{0085}' | '\u{2028}' | '\u{2029}'))
}

impl MemoryFiles {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self { directory: directory.into() }
    }

    fn profile_path(&self) -> PathBuf {
        self.directory.join("PROFILE.md")
    }

    fn context_path(&self) -> PathBuf {
        self.directory.join("CONTEXT.md")
    }

    pub fn profile(&self) -> String {
        read_string(&self.profile_path()).unwrap_or_default()
    }

    pub fn context(&self) -> String {
        read_string(&self.context_path()).unwrap_or_default()
    }

    pub fn write_profile(&self, text: &str) -> Result<(), BrainError> {
        self.write(text, &self.profile_path())
    }

    pub fn write_context(&self, text: &str) -> Result<(), BrainError> {
        self.write(text, &self.context_path())
    }

    pub fn profile_field(&self, name: &str) -> Option<String> {
        let prefix = format!("- {}:", name.to_lowercase());
        self.profile()
            .split('\n')
            .filter(|line| !line.is_empty())
            .find(|line| perry_core::text::has_prefix(&line.to_lowercase(), &prefix))
            .map(|line| {
                let rest: String = line.chars().skip(prefix.chars().count()).collect();
                rest.trim_matches(is_horizontal_whitespace).to_owned()
            })
    }

    pub fn set_profile_field(&self, name: &str, value: &str) -> Result<(), BrainError> {
        let prefix = format!("- {}:", name.to_lowercase());
        let profile = self.profile();
        let mut lines: Vec<String> = profile.split('\n').map(str::to_owned).collect();
        if lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        let trimmed = perry_core::text::trim(value);
        let line = format!("- {name}: {trimmed}");
        if let Some(index) =
            lines.iter().position(|existing| perry_core::text::has_prefix(&existing.to_lowercase(), &prefix))
        {
            if trimmed.is_empty() {
                lines.remove(index);
            } else {
                lines[index] = line;
            }
        } else if !trimmed.is_empty() {
            lines.push(line);
        }
        self.write_profile(&lines.iter().map(|line| format!("{line}\n")).collect::<String>())
    }

    pub fn prompt_block(&self) -> String {
        let mut sections = Vec::new();
        let profile = self.profile();
        let context = self.context();
        let (profile, context) = (perry_core::text::trim(&profile), perry_core::text::trim(&context));
        if !profile.is_empty() {
            sections.push(format!("Profile:\n{profile}"));
        }
        if !context.is_empty() {
            sections.push(format!("Current context:\n{context}"));
        }
        sections.join("\n\n")
    }

    fn write(&self, text: &str, path: &Path) -> Result<(), BrainError> {
        std::fs::create_dir_all(&self.directory)?;
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let temporary = self.directory.join(format!(".{name}.tmp"));
        write_atomic(&temporary, text.as_bytes())?;
        replace_item(path, &temporary)?;
        Ok(())
    }
}
