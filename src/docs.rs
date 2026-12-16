//! Option catalogues parsed from the HTML manuals of Home Manager and nix-darwin.
//!
//! Both manuals mark each option with an element whose id is `opt-<name>`,
//! followed by the description and the labelled fields "Type:", "Default:",
//! "Example:" and "Declared by:". Home Manager (mdBook) puts the id on an
//! `<h2>` and the fields in the siblings up to the next heading; nix-darwin
//! (DocBook) puts it inside a `<dt>` and the fields in the `<dd>` after it.

use std::collections::HashSet;

use scraper::{ElementRef, Html, Node, Selector};

#[derive(Debug, Default, PartialEq)]
pub struct DocOption {
    pub name: String,
    pub r#type: Option<String>,
    pub default: Option<String>,
    pub example: Option<String>,
    pub description: String,
    pub declared: Option<String>,
}

pub fn parse(html: &str) -> Vec<DocOption> {
    let doc = Html::parse_document(html);
    let anchors = Selector::parse(r#"[id^="opt-"]"#).expect("valid selector");
    let mut seen = HashSet::new();
    doc.select(&anchors)
        .filter_map(|anchor| {
            let mut text = String::new();
            match anchor
                .ancestors()
                .filter_map(ElementRef::wrap)
                .find(|e| e.value().name() == "dt")
            {
                Some(dt) => {
                    push_text(dt, &mut text);
                    text.push('\n');
                    let dd = dt.next_siblings().filter_map(ElementRef::wrap).next()?;
                    push_text(dd, &mut text);
                }
                None => {
                    push_text(anchor, &mut text);
                    text.push('\n');
                    let body = anchor
                        .next_siblings()
                        .filter_map(ElementRef::wrap)
                        .take_while(|e| !ends_entry(e));
                    for e in body {
                        text.push('\n');
                        push_text(e, &mut text);
                        text.push('\n');
                    }
                }
            }
            parse_one(&normalize(&text))
        })
        .filter(|o| seen.insert(o.name.clone()))
        .collect()
}

/// A sibling that starts the next entry or section in the mdBook layout.
fn ends_entry(e: &ElementRef) -> bool {
    matches!(e.value().name(), "h1" | "h2" | "h3")
        || e.value().id().is_some_and(|id| id.starts_with("opt-"))
}

fn parse_one(text: &str) -> Option<DocOption> {
    let mut lines = text.lines().map(str::trim).skip_while(|l| l.is_empty());
    let mut opt = DocOption {
        name: lines.next()?.to_string(),
        ..Default::default()
    };
    let mut field = String::new();
    let mut current: Option<&str> = None;
    let store = |label: Option<&str>, value: &mut String, opt: &mut DocOption| {
        let v = std::mem::take(value).trim().to_string();
        match label {
            None => opt.description = v,
            Some(_) if v.is_empty() => {}
            Some("Type:") => opt.r#type = Some(v),
            Some("Default:") => opt.default = Some(v),
            Some("Example:") => opt.example = Some(v),
            // Only the first declaration: the rest of the segment can hold page chrome.
            Some(_) => {
                opt.declared = v
                    .lines()
                    .next()
                    .map(|l| l.trim_matches(['<', '>']).to_string())
            }
        }
    };
    for line in lines {
        let label = ["Type:", "Default:", "Example:", "Declared by:"]
            .into_iter()
            .find(|l| line.starts_with(l));
        if let Some(l) = label {
            store(current, &mut field, &mut opt);
            current = Some(l);
            field.push_str(line[l.len()..].trim());
        } else {
            if !field.is_empty() {
                field.push('\n');
            }
            field.push_str(line);
        }
    }
    store(current, &mut field, &mut opt);
    Some(opt)
}

/// Appends the text under `e`, with a line break around each block element.
fn push_text(e: ElementRef, out: &mut String) {
    for child in e.children() {
        match child.value() {
            Node::Text(t) => out.push_str(t),
            Node::Element(el) => {
                let block = matches!(
                    el.name(),
                    "p" | "br"
                        | "li"
                        | "pre"
                        | "dd"
                        | "dt"
                        | "tr"
                        | "div"
                        | "ul"
                        | "ol"
                        | "dl"
                        | "h2"
                        | "table"
                );
                if block {
                    out.push('\n');
                }
                push_text(ElementRef::wrap(child).expect("element node"), out);
                if block {
                    out.push('\n');
                }
            }
            _ => {}
        }
    }
}

/// Trailing spaces removed and runs of blank lines collapsed to one.
fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MDBOOK: &str = r##"<h1 id="mpd">mpd</h1>
<h2 id="opt-services.mpd.enable"><a class="header" href="#opt-services.mpd.enable">services.mpd.enable</a></h2>
<p>Whether to enable MPD, the music player daemon.</p>
<p><em>Type:</em>
boolean</p>
<p><em>Default:</em></p>
<pre><code class="language-nix">false
</code></pre>
<p><em>Declared by:</em></p>
<ul>
<li><a href="https://github.com/nix-community/home-manager/blob/master/modules/services/mpd.nix">&lt;home-manager/modules/services/mpd.nix&gt;</a></li>
</ul>
<h2 id="opt-services.mpd.extraArgs"><a class="header" href="#opt-services.mpd.extraArgs">services.mpd.extraArgs</a></h2>
<p>Extra arguments, such as <code>--verbose</code> &amp; more.</p>
<p><em>Type:</em>
list of string</p>
<p><em>Example:</em></p>
<pre><code class="language-nix">[ &quot;--verbose&quot; ]
</code></pre>
<div style="break-before: page;"></div>
<h1 id="next">next page</h1>"##;

    const DOCBOOK: &str = r##"<dl class="variablelist"><dt>
 <span class="term">
 <a id="opt-services.openssh.enable"></a><a class="term" href="#opt-services.openssh.enable"><code class="option">services.openssh.enable</code>
  </a>
 </span>
</dt>
<dd>
<p>Whether to enable Apple’s built-in OpenSSH server.</p><p>The default is null.</p>

<p><span class="emphasis"><em>Type:</em></span>
null or boolean</p>

<p><span class="emphasis"><em>Default:</em></span></p><pre><code class="programlisting nix">null
</code></pre>

<p><span class="emphasis"><em>Declared by:</em></span></p>
<table border="0" summary="Simple list" class="simplelist">
<tr><td>
<code class="filename"><a class="filename" href="https://github.com/nix-darwin/nix-darwin/blob/x/modules/services/openssh.nix">
&lt;nix-darwin/modules/services/openssh.nix&gt;
</a></code>
</td></tr>
</table>
</dd>
</dl>"##;

    #[test]
    fn parses_mdbook_options() {
        let opts = parse(MDBOOK);
        assert_eq!(opts.len(), 2);
        assert_eq!(
            opts[0],
            DocOption {
                name: "services.mpd.enable".into(),
                r#type: Some("boolean".into()),
                default: Some("false".into()),
                example: None,
                description: "Whether to enable MPD, the music player daemon.".into(),
                declared: Some("home-manager/modules/services/mpd.nix".into()),
            }
        );
        assert_eq!(
            opts[1].description,
            "Extra arguments, such as --verbose & more."
        );
        assert_eq!(opts[1].example.as_deref(), Some("[ \"--verbose\" ]"));
        assert!(!opts[1].description.contains("next page"));
    }

    #[test]
    fn parses_docbook_options() {
        let opts = parse(DOCBOOK);
        assert_eq!(opts.len(), 1);
        let o = &opts[0];
        assert_eq!(o.name, "services.openssh.enable");
        assert_eq!(o.r#type.as_deref(), Some("null or boolean"));
        assert_eq!(o.default.as_deref(), Some("null"));
        assert_eq!(
            o.description,
            "Whether to enable Apple’s built-in OpenSSH server.\n\nThe default is null."
        );
        assert_eq!(
            o.declared.as_deref(),
            Some("nix-darwin/modules/services/openssh.nix")
        );
    }

    #[test]
    fn empty_label_leaves_the_field_unset() {
        let html = r##"<h2 id="opt-a.b">a.b</h2><p>Desc.</p><p><em>Type:</em> boolean</p><p><em>Example:</em></p><p><em>Declared by:</em></p><ul><li>&lt;m/a.nix&gt;</li></ul>"##;
        let o = &parse(html)[0];
        assert_eq!(o.example, None);
        assert_eq!(o.r#type.as_deref(), Some("boolean"));
        assert_eq!(o.declared.as_deref(), Some("m/a.nix"));
    }

    #[test]
    fn duplicate_names_keep_the_first() {
        let html = format!("{MDBOOK}{MDBOOK}");
        assert_eq!(parse(&html).len(), 2);
    }

    #[test]
    fn nested_value_list_stays_in_the_description() {
        let html = r##"<dl class="variablelist"><dt><span class="term"><a id="opt-x.kind"></a><a class="term" href="#opt-x.kind"><code class="option">x.kind</code></a></span></dt>
<dd><p>Valid values:</p><div class="variablelist"><dl class="variablelist"><dt><span class="term">Background</span></dt><dd><p>Runs later.</p></dd></dl></div>
<p><span class="emphasis"><em>Type:</em></span> one of &ldquo;Background&rdquo;</p>
<p><span class="emphasis"><em>Declared by:</em></span></p><code class="filename"><a>&lt;nix-darwin/modules/x.nix&gt;</a></code></dd>
<dt><span class="term"><a id="opt-x.next"></a><code class="option">x.next</code></span></dt><dd><p>Next.</p></dd></dl>"##;
        let opts = parse(html);
        assert_eq!(opts.len(), 2);
        assert_eq!(opts[0].name, "x.kind");
        assert_eq!(
            opts[0].r#type.as_deref(),
            Some("one of \u{201c}Background\u{201d}")
        );
        assert_eq!(
            opts[0].declared.as_deref(),
            Some("nix-darwin/modules/x.nix")
        );
        assert!(
            opts[0].description.contains("Background\n\nRuns later."),
            "{:?}",
            opts[0].description
        );
        assert_eq!(opts[1].description, "Next.");
    }
}
