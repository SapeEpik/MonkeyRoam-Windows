// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::search::Kind;
pub(crate) const LIMIT: usize = 500;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Hit {
    pub path: PathBuf,
    pub dir: bool,
}
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Filter {
    pub text: String,
    pub kind: Kind,
    pub scope: Option<PathBuf>,
    pub extension: String,
    pub folder: String,
    // Apply picker constraints before the hit limit. Old clients omit this list.
    #[serde(default)]
    pub allowed_extensions: Vec<String>,
}
impl Filter {
    pub(super) fn allows_extension(&self, ext: &str) -> bool {
        self.allowed_extensions.is_empty()
            || self
                .allowed_extensions
                .iter()
                .any(|e| e.eq_ignore_ascii_case(ext))
    }
}
#[derive(Default)]
struct Query {
    terms: Vec<String>,
    exclude: Vec<String>,
    drives: Vec<String>,
    ext: Vec<String>,
    paths: Vec<String>,
    kind: Kind,
}
fn parts(s: &str) -> Vec<String> {
    let mut list = Vec::new();
    let mut quoted = false;
    let mut part = String::new();
    for c in s.chars() {
        if c == '"' {
            quoted = !quoted
        } else if c.is_whitespace() && !quoted {
            if !part.is_empty() {
                list.push(std::mem::take(&mut part))
            }
        } else {
            part.push(c)
        }
    }
    if !part.is_empty() {
        list.push(part)
    }
    list
}
fn within(path: &str, root: &str) -> bool {
    let root = root.trim_end_matches('\\');
    path == root || path.strip_prefix(root).is_some_and(|s| s.starts_with('\\'))
}
impl Query {
    fn parse(f: &Filter) -> Self {
        let mut q = Self {
            kind: f.kind,
            ..Default::default()
        };
        let mut text = f.text.to_lowercase();
        if !f.folder.trim().is_empty() {
            q.paths.push(
                f.folder
                    .trim()
                    .trim_matches('"')
                    .replace('/', "\\")
                    .to_lowercase(),
            );
        }
        if !f.extension.is_empty() {
            text.push_str(" ext:");
            text.push_str(&f.extension.to_lowercase().replace(' ', ""))
        }
        for token in parts(&text) {
            let (field, value) = token.split_once(':').unwrap_or(("", &token));
            match field {
                "file" | "folder" => {
                    q.kind = if field == "file" {
                        Kind::Files
                    } else {
                        Kind::Folders
                    };
                    if !value.is_empty() {
                        q.terms.push(value.to_owned())
                    }
                }
                "drive" => q.drives.extend(
                    value
                        .split([',', ';'])
                        .filter(|s| !s.is_empty())
                        .map(|s| format!("{}:", s.trim_end_matches([':', '\\']))),
                ),
                "ext" => q.ext.extend(
                    value
                        .split([',', ';'])
                        .map(|s| s.trim_start_matches('.'))
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                ),
                "path" | "in" => q.paths.push(value.replace('/', "\\")),
                _ if field.len() == 1 && field.as_bytes()[0].is_ascii_alphabetic() => {
                    q.paths.push(token.replace('/', "\\"))
                }
                _ if token.starts_with("*.") && token.len() > 2 => q.ext.push(token[2..].into()),
                _ if token.starts_with('!') && token.len() > 1 => q.exclude.push(token[1..].into()),
                _ => q.terms.push(token),
            }
        }
        q.terms.sort_by_key(|s| std::cmp::Reverse(s.len()));
        q
    }
}
pub(crate) fn highlight_terms(filter: &Filter) -> Vec<String> {
    let mut q = Query::parse(filter);
    q.terms.extend(q.ext.into_iter().map(|s| format!(".{s}")));
    q.terms
}
pub(super) fn find(db: &Db, filter: &Filter, cancel: impl Fn() -> bool) -> Vec<Hit> {
    let q = Query::parse(filter);
    let scope = filter
        .scope
        .as_ref()
        .map(|p| p.to_string_lossy().to_lowercase());
    let mut hits = Vec::new();
    // A required term (or sole extension) lets us jump straight to candidate
    // records. Only ASCII directories guarantee identical byte offsets after folding.
    let needle = q
        .terms
        .first()
        .or_else(|| (q.ext.len() == 1).then(|| &q.ext[0]))
        .filter(|s| !s.is_empty())
        .map(|s| memchr::memmem::Finder::new(s.as_bytes()));
    let matches = |line: &str| {
        let name = &line[1..];
        let dir = line.starts_with('d');
        if q.terms.iter().any(|t| !name.contains(t)) || q.exclude.iter().any(|t| name.contains(t)) {
            return false;
        }
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        (dir || filter.allows_extension(ext))
            && q.kind.matches(dir, ext)
            && (q.ext.is_empty() || (!dir && q.ext.iter().any(|s| s == ext)))
    };
    for (parent, d) in &db.dirs {
        if cancel() {
            return vec![];
        }
        let folded = if d.folded.is_empty() {
            &d.names
        } else {
            &d.folded
        };
        if scope.as_ref().is_some_and(|s| !within(&d.path, s))
            || (!q.drives.is_empty() && !q.drives.iter().any(|root| within(&d.path, root)))
            || q.paths.iter().any(|s| {
                if s.contains(':') || s.starts_with(r"\\") {
                    !within(&d.path, s)
                } else {
                    !d.path.contains(s)
                }
            })
        {
            continue;
        }
        if let Some(finder) = &needle {
            let bytes = folded.as_bytes();
            let Some(first) = finder.find(bytes) else {
                continue;
            };
            if d.ascii {
                let mut cursor = 0;
                let mut pos = first;
                loop {
                    if cancel() {
                        return vec![];
                    }
                    let start = memchr::memrchr(b'\n', &bytes[cursor..pos])
                        .map_or(cursor, |i| cursor + i + 1);
                    let end = memchr::memchr(b'\n', &bytes[pos..]).map_or(bytes.len(), |i| pos + i);
                    let line = folded[start..end].trim_end_matches('\r');
                    if !line.is_empty() && matches(line) {
                        hits.push(Hit {
                            path: parent.join(d.original(start + 1, start + line.len()).as_ref()),
                            dir: line.starts_with('d'),
                        });
                        if hits.len() == LIMIT {
                            return hits;
                        }
                    }
                    if end == bytes.len() {
                        break;
                    }
                    cursor = end + 1;
                    let Some(next) = finder.find(&bytes[cursor..]) else {
                        break;
                    };
                    pos = cursor + next;
                }
                continue;
            }
        }
        for (i, (line, raw)) in folded.lines().zip(d.names.lines()).enumerate() {
            if i % 1024 == 0 && cancel() {
                return vec![];
            }
            if !matches(line) {
                continue;
            }
            let dir = line.starts_with('d');
            let offset = raw.as_ptr() as usize - d.names.as_ptr() as usize;
            hits.push(Hit {
                path: parent.join(d.original(offset + 1, offset + raw.len()).as_ref()),
                dir,
            });
            if hits.len() == LIMIT {
                return hits;
            }
        }
    }
    hits
}
