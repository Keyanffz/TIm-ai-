//! `tim-ai db-check`: cek statis migrasi Laravel yang berubah (kolom ganda, index ganda, foreignId tanpa constraint).

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::gitutil;

static DOWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bfunction\s+down\s*\(").expect("regex tetap"));
static BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"Schema::(create|table)\s*\(\s*(?:'([^']+)'|"([^"]+)")\s*,"#).expect("regex tetap"));
static DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\$table->(\w+)\s*\((\s*(?:\[[^\]]*\]|['"][^'"]+['"])?)[^;]*;"#).expect("regex tetap")
});
static LITERAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"['"]([^'"]+)['"]"#).expect("regex tetap"));
static FLAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"->(unique|index)\s*\(").expect("regex tetap"));
static CONSTRAINED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"->constrained\s*\(").expect("regex tetap"));

const KEYS: [&str; 6] = ["primary", "unique", "index", "fullText", "spatialIndex", "foreign"];
const SHORTHANDS: [&str; 6] = [
    "id",
    "timestamps",
    "timestampsTz",
    "softDeletes",
    "softDeletesTz",
    "rememberToken",
];

fn implied_columns(kind: &str) -> Vec<String> {
    let names: &[&str] = match kind {
        "timestamps" | "timestampsTz" => &["created_at", "updated_at"],
        "softDeletes" | "softDeletesTz" => &["deleted_at"],
        "rememberToken" => &["remember_token"],
        _ => &["id"],
    };
    names.iter().map(|s| (*s).to_string()).collect()
}

/// Temuan untuk satu berkas migrasi (bagian `up` saja).
#[must_use]
pub fn errors(source: &str) -> Vec<String> {
    let up = DOWN.split(source).next().unwrap_or_default();
    let blocks: Vec<_> = BLOCK.captures_iter(up).collect();
    let mut out = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        let action = &block[1];
        let table = block.get(2).or_else(|| block.get(3)).map_or("", |m| m.as_str());
        let start = block.get(0).map_or(0, |m| m.end());
        let end = blocks.get(i + 1).and_then(|b| b.get(0)).map_or(up.len(), |m| m.start());
        let mut columns: BTreeSet<String> = BTreeSet::new();
        let mut constraints: BTreeSet<(String, Vec<String>)> = BTreeSet::new();
        let mut implicit: BTreeSet<String> = BTreeSet::new();
        for call in DECLARATION.captures_iter(&up[start..end]) {
            let (kind, args, whole) = (&call[1], &call[2], &call[0]);
            let mut names: Vec<String> = LITERAL.captures_iter(args).map(|c| c[1].to_string()).collect();
            if KEYS.contains(&kind) && !names.is_empty() {
                let key = (kind.to_string(), names.iter().map(|n| n.to_lowercase()).collect());
                if !constraints.insert(key) {
                    out.push(format!("{table}: {kind} ganda untuk {}", names.join(", ")));
                }
            } else if !kind.starts_with("drop") && !kind.starts_with("rename") {
                if SHORTHANDS.contains(&kind) && names.is_empty() {
                    names = implied_columns(kind);
                }
                for name in names.iter().map(|n| n.to_lowercase()) {
                    if !columns.insert(name.clone()) {
                        out.push(format!("{table}: kolom ganda {name}"));
                    }
                    for flag in FLAG.captures_iter(whole) {
                        if !constraints.insert((flag[1].to_string(), vec![name.clone()])) {
                            out.push(format!("{table}: {} ganda untuk {name}", &flag[1]));
                        }
                    }
                    if kind == "foreignId" && !CONSTRAINED.is_match(whole) {
                        implicit.insert(name.clone());
                    }
                }
            }
        }
        for (kind, names) in &constraints {
            for name in names {
                if action == "create" && !columns.contains(name) {
                    out.push(format!(
                        "{table}: {kind} menunjuk kolom yang tidak dideklarasikan: {name}"
                    ));
                }
                if kind == "foreign" {
                    implicit.remove(name);
                }
            }
        }
        out.extend(
            implicit
                .iter()
                .map(|n| format!("{table}: foreignId {n} tanpa foreign key")),
        );
    }
    out
}

/// Temuan semua migrasi yang berubah atau baru, dan jumlah berkas migrasi yang dicek.
///
/// # Errors
/// git gagal.
pub fn check(repo: &Path) -> anyhow::Result<(Vec<String>, usize)> {
    let changed = gitutil::git(
        repo,
        &["diff", gitutil::base(repo), "--name-only", "--no-renames", "-z"],
        &[0],
    )?;
    let mut paths: BTreeSet<String> = changed
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    paths.extend(gitutil::untracked(repo)?);
    let files: Vec<String> = paths
        .into_iter()
        .filter(|p| p.starts_with("database/migrations/") && p.rsplit_once('.').is_some_and(|(_, ext)| ext == "php"))
        .collect();
    let mut findings = Vec::new();
    for rel in &files {
        let file = repo.join(rel);
        if file.is_file() && !file.is_symlink() {
            let text = fs::read_to_string(&file)?;
            findings.extend(errors(&text).into_iter().map(|issue| format!("{rel}: {issue}")));
        }
    }
    Ok((findings, files.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_duplicate_columns_keys_and_loose_foreign_ids() {
        let src = r"<?php
return new class extends Migration {
    public function up(): void {
        Schema::create('posts', function (Blueprint $table) {
            $table->id();
            $table->string('slug')->unique();
            $table->string('slug');
            $table->unique('slug');
            $table->index(['judul']);
            $table->foreignId('user_id');
            $table->foreignId('kategori_id')->constrained();
            $table->timestamps();
        });
    }
    public function down(): void { Schema::create('posts', function ($t) { $t->id(); $t->id(); }); }
};";
        let found = errors(src);
        for needle in [
            "posts: kolom ganda slug",
            "posts: unique ganda untuk slug",
            "posts: index menunjuk kolom yang tidak dideklarasikan: judul",
            "posts: foreignId user_id tanpa foreign key",
        ] {
            assert!(found.iter().any(|f| f == needle), "{needle} {found:?}");
        }
        assert!(!found.iter().any(|f| f.contains("kategori_id")));
        assert!(!found.iter().any(|f| f.contains("kolom ganda id")));
    }

    #[test]
    fn check_only_reads_changed_migrations() {
        let (_t, repo) = crate::testutil::git_repo();
        std::fs::create_dir_all(repo.join("database/migrations")).unwrap();
        std::fs::write(
            repo.join("database/migrations/2026_x.php"),
            "Schema::create(\"a\", function ($table) { $table->id(); $table->id(); });",
        )
        .unwrap();
        let (findings, count) = check(&repo).unwrap();
        assert_eq!(count, 1);
        assert_eq!(findings, ["database/migrations/2026_x.php: a: kolom ganda id"]);
    }
}
