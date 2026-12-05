#![forbid(unsafe_code)]

//! Standalone offline HTML/CSS bundle rewriter and no-overwrite disk writer.
//!
//! Operates strictly on caller-supplied HTML and subresource buffers:
//! - Never fetches over the network or opens sockets.
//! - Resolves HTML `<base href>` and removes `<base>` from bundled output.
//! - Recursively rewrites relative `@import` and `url(...)` references in
//!   nested stylesheets against each stylesheet's own source URL.
//! - Strips active scripts, inline event handlers, frames, plugins, meta
//!   http-equiv directives, and `javascript:` / `vbscript:` URLs.
//! - Writes strictly relative paths (`assets/res-NNNN.<ext>` from `index.html`
//!   and `res-NNNN.<ext>` within `assets/`) so bundles work after moving.
//! - Refuses to overwrite existing directories or files.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

mod css;
mod html;
mod url_resolve;
mod writer;

use url_resolve::{CanonicalUrl, ResolvedRef, resolve_reference};

pub const ENTRY_FILE_NAME: &str = "index.html";
pub const ASSETS_DIR_NAME: &str = "assets";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Css,
    Svg,
    Png,
    Jpeg,
    Gif,
    Webp,
    Avif,
    Ico,
    Woff2,
    Woff,
    Ttf,
    Otf,
}

impl ResourceKind {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Css => "css",
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Avif => "avif",
            Self::Ico => "ico",
            Self::Woff2 => "woff2",
            Self::Woff => "woff",
            Self::Ttf => "ttf",
            Self::Otf => "otf",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuppliedResource {
    pub url: String,
    pub kind: ResourceKind,
    pub bytes: Vec<u8>,
}

impl SuppliedResource {
    pub fn new(url: impl Into<String>, kind: ResourceKind, bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            url: url.into(),
            kind,
            bytes: bytes.into(),
        }
    }

    pub fn css(url: impl Into<String>, css_source: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            kind: ResourceKind::Css,
            bytes: css_source.into().into_bytes(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundleLimits {
    pub max_html_bytes: usize,
    pub max_resources: usize,
    pub max_resource_bytes: usize,
    pub max_total_bytes: usize,
    pub max_css_import_depth: usize,
}

impl Default for BundleLimits {
    fn default() -> Self {
        Self {
            max_html_bytes: 2 * 1024 * 1024,
            max_resources: 128,
            max_resource_bytes: 4 * 1024 * 1024,
            max_total_bytes: 16 * 1024 * 1024,
            max_css_import_depth: 8,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BundleInput<'a> {
    pub document_url: &'a str,
    pub html: &'a str,
    pub resources: &'a [SuppliedResource],
    pub limits: BundleLimits,
}

impl<'a> BundleInput<'a> {
    pub fn new(document_url: &'a str, html: &'a str, resources: &'a [SuppliedResource]) -> Self {
        Self {
            document_url,
            html,
            resources,
            limits: BundleLimits::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundledAsset {
    pub file_name: String,
    pub relative_path: String,
    pub source_url: String,
    pub kind: ResourceKind,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BundleReport {
    pub document_url: String,
    pub effective_base_url: String,
    pub rewritten_references: usize,
    pub omitted_unbundled_references: usize,
    pub omitted_cyclic_imports: usize,
    pub stripped_base_tags: usize,
    pub stripped_scripts: usize,
    pub stripped_active_elements: usize,
    pub stripped_event_attributes: usize,
    pub neutralized_urls: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfflineBundle {
    pub html: String,
    pub assets: Vec<BundledAsset>,
    pub report: BundleReport,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrittenBundle {
    pub bundle_dir: PathBuf,
    pub entry_html: PathBuf,
    pub assets_dir: PathBuf,
    pub asset_files: Vec<PathBuf>,
}

#[derive(Debug)]
pub enum BundleError {
    InvalidDocumentUrl,
    InvalidResourceUrl(String),
    DuplicateResourceUrl(String),
    InvalidUtf8Resource(String),
    LimitExceeded(&'static str),
    InvalidDestination(&'static str),
    DestinationExists(PathBuf),
    Io(io::Error),
}

impl fmt::Display for BundleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDocumentUrl => {
                f.write_str("document URL must be an HTTP(S) URL without credentials")
            }
            Self::InvalidResourceUrl(url) => {
                write!(f, "invalid supplied resource HTTP(S) URL: {url}")
            }
            Self::DuplicateResourceUrl(url) => {
                write!(f, "duplicate supplied resource URL: {url}")
            }
            Self::InvalidUtf8Resource(url) => {
                write!(f, "text resource is not valid UTF-8: {url}")
            }
            Self::LimitExceeded(bound) => {
                write!(f, "offline bundle limit exceeded: {bound}")
            }
            Self::InvalidDestination(reason) => {
                write!(f, "invalid offline bundle destination: {reason}")
            }
            Self::DestinationExists(path) => {
                write!(f, "refusing to overwrite existing path: {}", path.display())
            }
            Self::Io(err) => write!(f, "offline bundle I/O error: {err}"),
        }
    }
}

impl Error for BundleError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CssOrigin {
    HtmlDocument,
    AssetDirectory,
}

impl CssOrigin {
    fn format_path(self, file_name: &str, fragment: Option<&str>) -> String {
        let mut out = match self {
            Self::HtmlDocument => format!("{ASSETS_DIR_NAME}/{file_name}"),
            Self::AssetDirectory => file_name.to_owned(),
        };
        if let Some(frag) = fragment {
            out.push('#');
            out.push_str(frag);
        }
        out
    }
}

pub(crate) struct Bundler<'a> {
    pub(crate) document_url: CanonicalUrl,
    resources: &'a [SuppliedResource],
    catalog: BTreeMap<CanonicalUrl, usize>,
    limits: BundleLimits,
    assigned_names: BTreeMap<CanonicalUrl, String>,
    finalized_assets: BTreeMap<CanonicalUrl, BundledAsset>,
    asset_order: Vec<CanonicalUrl>,
    active_css_stack: Vec<CanonicalUrl>,
    active_svg_stack: Vec<CanonicalUrl>,
    output_bytes: usize,
    pub(crate) report: BundleReport,
}

impl<'a> Bundler<'a> {
    fn new(input: &'a BundleInput<'a>) -> Result<Self, BundleError> {
        if input.html.len() > input.limits.max_html_bytes {
            return Err(BundleError::LimitExceeded("HTML byte size"));
        }
        if input.resources.len() > input.limits.max_resources {
            return Err(BundleError::LimitExceeded("resource count"));
        }
        let document_url = CanonicalUrl::parse_document_url(input.document_url)
            .ok_or(BundleError::InvalidDocumentUrl)?;

        let mut total_input = input.html.len();
        let mut catalog = BTreeMap::new();
        for (idx, resource) in input.resources.iter().enumerate() {
            if resource.bytes.len() > input.limits.max_resource_bytes {
                return Err(BundleError::LimitExceeded("single resource byte size"));
            }
            total_input = total_input
                .checked_add(resource.bytes.len())
                .ok_or(BundleError::LimitExceeded("total input byte size"))?;
            if total_input > input.limits.max_total_bytes {
                return Err(BundleError::LimitExceeded("total input byte size"));
            }
            let canonical = CanonicalUrl::parse_no_fragment(&resource.url)
                .ok_or_else(|| BundleError::InvalidResourceUrl(resource.url.clone()))?;
            if catalog.insert(canonical.clone(), idx).is_some() {
                return Err(BundleError::DuplicateResourceUrl(canonical.as_string()));
            }
        }

        let doc_str = document_url.as_string();
        let report = BundleReport {
            document_url: doc_str.clone(),
            effective_base_url: doc_str,
            ..BundleReport::default()
        };

        Ok(Self {
            document_url,
            resources: input.resources,
            catalog,
            limits: input.limits,
            assigned_names: BTreeMap::new(),
            finalized_assets: BTreeMap::new(),
            asset_order: Vec::new(),
            active_css_stack: Vec::new(),
            active_svg_stack: Vec::new(),
            output_bytes: 0,
            report,
        })
    }

    pub(crate) fn add_output_bytes(&mut self, count: usize) -> Result<(), BundleError> {
        let updated = self
            .output_bytes
            .checked_add(count)
            .ok_or(BundleError::LimitExceeded("total output byte size"))?;
        if updated > self.limits.max_total_bytes {
            return Err(BundleError::LimitExceeded("total output byte size"));
        }
        self.output_bytes = updated;
        Ok(())
    }

    fn reserve_name(&mut self, url: &CanonicalUrl, kind: ResourceKind) -> String {
        if let Some(existing) = self.assigned_names.get(url) {
            return existing.clone();
        }
        let next_index = self.assigned_names.len() + 1;
        let ext = kind.extension();
        let generated = format!("res-{next_index:04}.{ext}");
        self.assigned_names.insert(url.clone(), generated.clone());
        self.asset_order.push(url.clone());
        generated
    }

    pub(crate) fn resolve_stylesheet(
        &mut self,
        base: &CanonicalUrl,
        raw_ref: &str,
        origin: CssOrigin,
    ) -> Result<Option<String>, BundleError> {
        let (url, fragment) = match resolve_reference(base, raw_ref) {
            ResolvedRef::Http(url, fragment) => (url, fragment),
            ResolvedRef::DangerousScheme => {
                self.report.neutralized_urls += 1;
                self.report.omitted_unbundled_references += 1;
                return Ok(None);
            }
            _ => {
                self.report.omitted_unbundled_references += 1;
                return Ok(None);
            }
        };

        let Some(&idx) = self.catalog.get(&url) else {
            self.report.omitted_unbundled_references += 1;
            return Ok(None);
        };
        let resource = &self.resources[idx];
        if resource.kind != ResourceKind::Css {
            self.report.omitted_unbundled_references += 1;
            return Ok(None);
        }

        if self.active_css_stack.contains(&url) {
            self.report.omitted_cyclic_imports += 1;
            return Ok(None);
        }

        let file_name = if let Some(done) = self.finalized_assets.get(&url) {
            done.file_name.clone()
        } else {
            if self.active_css_stack.len() >= self.limits.max_css_import_depth {
                return Err(BundleError::LimitExceeded("CSS @import depth"));
            }
            let css_text = std::str::from_utf8(&resource.bytes)
                .map_err(|_| BundleError::InvalidUtf8Resource(url.as_string()))?;
            let reserved = self.reserve_name(&url, ResourceKind::Css);
            self.active_css_stack.push(url.clone());
            let out = css::rewrite_stylesheet(css_text, &url, CssOrigin::AssetDirectory, self);
            self.active_css_stack.pop();
            let rewritten = out?;
            self.add_output_bytes(rewritten.len())?;
            let rel_path = format!("{ASSETS_DIR_NAME}/{reserved}");
            let asset = BundledAsset {
                file_name: reserved.clone(),
                relative_path: rel_path,
                source_url: url.as_string(),
                kind: ResourceKind::Css,
                bytes: rewritten.into_bytes(),
            };
            self.finalized_assets.insert(url.clone(), asset);
            reserved
        };

        self.report.rewritten_references += 1;
        Ok(Some(origin.format_path(&file_name, fragment.as_deref())))
    }

    pub(crate) fn resolve_subresource(
        &mut self,
        base: &CanonicalUrl,
        raw_ref: &str,
        origin: CssOrigin,
        allow_same_doc_fragment: bool,
    ) -> Result<Option<String>, BundleError> {
        let (url, fragment) = match resolve_reference(base, raw_ref) {
            ResolvedRef::SameDocumentFragment(frag) if allow_same_doc_fragment => {
                return Ok(Some(frag));
            }
            ResolvedRef::DangerousScheme => {
                self.report.neutralized_urls += 1;
                self.report.omitted_unbundled_references += 1;
                return Ok(None);
            }
            ResolvedRef::Http(url, fragment) => (url, fragment),
            _ => {
                self.report.omitted_unbundled_references += 1;
                return Ok(None);
            }
        };

        let Some(&idx) = self.catalog.get(&url) else {
            self.report.omitted_unbundled_references += 1;
            return Ok(None);
        };
        let resource = &self.resources[idx];
        if resource.kind == ResourceKind::Css {
            self.report.omitted_unbundled_references += 1;
            return Ok(None);
        }

        if resource.kind == ResourceKind::Svg && self.active_svg_stack.contains(&url) {
            self.report.omitted_unbundled_references += 1;
            return Ok(None);
        }

        let file_name = if let Some(done) = self.finalized_assets.get(&url) {
            done.file_name.clone()
        } else {
            let reserved = self.reserve_name(&url, resource.kind);
            let payload = if resource.kind == ResourceKind::Svg {
                if self.active_svg_stack.len() >= 4 {
                    return Err(BundleError::LimitExceeded("nested SVG depth"));
                }
                let svg_text = std::str::from_utf8(&resource.bytes)
                    .map_err(|_| BundleError::InvalidUtf8Resource(url.as_string()))?;
                self.active_svg_stack.push(url.clone());
                let sanitized = html::rewrite_svg_asset(svg_text, &url, self);
                self.active_svg_stack.pop();
                let sanitized = sanitized?;
                self.add_output_bytes(sanitized.len())?;
                sanitized.into_bytes()
            } else {
                self.add_output_bytes(resource.bytes.len())?;
                resource.bytes.clone()
            };
            let rel_path = format!("{ASSETS_DIR_NAME}/{reserved}");
            let asset = BundledAsset {
                file_name: reserved.clone(),
                relative_path: rel_path,
                source_url: url.as_string(),
                kind: resource.kind,
                bytes: payload,
            };
            self.finalized_assets.insert(url.clone(), asset);
            reserved
        };

        self.report.rewritten_references += 1;
        Ok(Some(origin.format_path(&file_name, fragment.as_deref())))
    }
}

pub fn build_bundle(input: &BundleInput<'_>) -> Result<OfflineBundle, BundleError> {
    let mut bundler = Bundler::new(input)?;
    let rewritten_html = html::rewrite_document(input.html, &mut bundler)?;
    bundler.add_output_bytes(rewritten_html.len())?;

    let mut assets = Vec::with_capacity(bundler.asset_order.len());
    for url in &bundler.asset_order {
        if let Some(asset) = bundler.finalized_assets.remove(url) {
            assets.push(asset);
        }
    }

    Ok(OfflineBundle {
        html: rewritten_html,
        assets,
        report: bundler.report,
    })
}

impl OfflineBundle {
    pub fn write_to_dir(&self, bundle_dir: &Path) -> Result<WrittenBundle, BundleError> {
        writer::write_bundle_to_dir(self, bundle_dir)
    }
}
