//! Help > Documentation: the user guide, inside the app. Its pages are the
//! Markdown files in the repository's `docs/` folder -- the same ones the
//! GitHub Pages site is made from -- built in, and shown by a small reader
//! of the Markdown they use: headings, paragraphs, lists, quotes, code and
//! pictures (from `docs/images`, built in too).

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use ui::{DocBlock, DocsWindow};

/// The guide online (GitHub Pages, from `docs/`).
pub const ONLINE: &str = "https://rustingtoast.github.io/Openbar5000/";

/// The pages, in order: (file, its Markdown).
const SOURCES: &[(&str, &str)] = &[
    ("index.md", include_str!("../../../docs/index.md")),
    ("basics.md", include_str!("../../../docs/basics.md")),
    ("getting-started.md", include_str!("../../../docs/getting-started.md")),
    ("playlists-and-library.md", include_str!("../../../docs/playlists-and-library.md")),
    ("layout-and-panels.md", include_str!("../../../docs/layout-and-panels.md")),
    ("vinyl-lyrics-equalizer.md", include_str!("../../../docs/vinyl-lyrics-equalizer.md")),
    ("playback.md", include_str!("../../../docs/playback.md")),
    ("themes.md", include_str!("../../../docs/themes.md")),
    ("statistics.md", include_str!("../../../docs/statistics.md")),
    ("performance.md", include_str!("../../../docs/performance.md")),
    ("integrations.md", include_str!("../../../docs/integrations.md")),
    ("troubleshooting.md", include_str!("../../../docs/troubleshooting.md")),
    ("plugins.md", include_str!("../../../docs/plugins.md")),
    ("skins.md", include_str!("../../../docs/skins.md")),
    ("testing.md", include_str!("../../../docs/testing.md")),
    ("developers.md", include_str!("../../../docs/developers.md")),
];

/// The pictures the pages show: (path as the Markdown gives it, the file).
const IMAGES: &[(&str, &[u8])] = &[
    ("images/player.jpg", include_bytes!("../../../docs/images/player.jpg")),
    ("images/playlist.jpg", include_bytes!("../../../docs/images/playlist.jpg")),
    ("images/layout.jpg", include_bytes!("../../../docs/images/layout.jpg")),
    ("images/vinyl.jpg", include_bytes!("../../../docs/images/vinyl.jpg")),
    ("images/theme-list.jpg", include_bytes!("../../../docs/images/theme-list.jpg")),
    ("images/icons.jpg", include_bytes!("../../../docs/images/icons.jpg")),
    ("images/year-review.jpg", include_bytes!("../../../docs/images/year-review.jpg")),
    ("images/performance.jpg", include_bytes!("../../../docs/images/performance.jpg")),
    ("images/plugins.jpg", include_bytes!("../../../docs/images/plugins.jpg")),
    ("images/plugins-menu.jpg", include_bytes!("../../../docs/images/plugins-menu.jpg")),
    ("images/queue.jpg", include_bytes!("../../../docs/images/queue.jpg")),
    ("images/focus-view.jpg", include_bytes!("../../../docs/images/focus-view.jpg")),
    ("images/big-cover.jpg", include_bytes!("../../../docs/images/big-cover.jpg")),
    ("images/lyrics-looks.jpg", include_bytes!("../../../docs/images/lyrics-looks.jpg")),
    ("images/lyrics-settings.jpg", include_bytes!("../../../docs/images/lyrics-settings.jpg")),
    ("images/plugin-panel.jpg", include_bytes!("../../../docs/images/plugin-panel.jpg")),
    ("images/skin-shelf.jpg", include_bytes!("../../../docs/images/skin-shelf.jpg")),
    ("images/skin-menu.jpg", include_bytes!("../../../docs/images/skin-menu.jpg")),
    ("images/skin-error.jpg", include_bytes!("../../../docs/images/skin-error.jpg")),
    ("images/demo-year-review.jpg", include_bytes!("../../../docs/images/demo-year-review.jpg")),
    ("images/pretend-day.jpg", include_bytes!("../../../docs/images/pretend-day.jpg")),
];

/// A picture, decoded: (the image, its width in pixels, height / width).
fn picture(path: &str) -> Option<(slint::Image, f32, f32)> {
    let (_, bytes) = IMAGES.iter().find(|(p, _)| *p == path)?;
    let decoded = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = decoded.dimensions();
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(decoded.as_raw(), width, height);
    Some((slint::Image::from_rgba8(buffer), width as f32, height as f32 / width as f32))
}

/// What a block of a page is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Title,
    Heading,
    Subheading,
    Paragraph,
    Bullet,
    /// A numbered step; its number is the block's `number`.
    Step,
    Quote,
    Code,
    /// A picture: its caption is the text, its file the `link`.
    Image,
}

impl Kind {
    fn id(self) -> &'static str {
        match self {
            Kind::Title => "title",
            Kind::Heading => "heading",
            Kind::Subheading => "subheading",
            Kind::Paragraph => "paragraph",
            Kind::Bullet => "bullet",
            Kind::Step => "step",
            Kind::Quote => "quote",
            Kind::Code => "code",
            Kind::Image => "image",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub kind: Kind,
    /// Plain text: the Markdown's emphasis, code marks and links taken out.
    pub text: String,
    pub number: u32,
    /// The page a block links to (its first link to one), to open it.
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub file: &'static str,
    pub title: String,
    /// Its front matter's `tag` ("dev": for developers), shown by its
    /// title; "" for none.
    pub tag: String,
    pub blocks: Vec<Block>,
}

/// Every page, read.
pub fn pages() -> Vec<Page> {
    SOURCES
        .iter()
        .map(|(file, markdown)| {
            let front = front_matter(markdown);
            let (title, blocks) = parse(markdown);
            Page {
                file,
                title: title.unwrap_or_else(|| file.trim_end_matches(".md").to_string()),
                tag: front.iter().find(|(key, _)| key == "tag").map(|(_, value)| value.to_uppercase()).unwrap_or_default(),
                blocks,
            }
        })
        .collect()
}

/// `markdown`'s front matter (`---` ... `---`, for GitHub Pages), as
/// (key, value) pairs.
pub fn front_matter(markdown: &str) -> Vec<(String, String)> {
    let mut lines = markdown.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Vec::new();
    }
    lines
        .take_while(|line| line.trim() != "---")
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_string(), value.trim().trim_matches('"').to_string()))
        .collect()
}

/// `markdown`'s title (its front matter's, or its first heading) and
/// blocks.
pub fn parse(markdown: &str) -> (Option<String>, Vec<Block>) {
    let mut title = None;
    let mut blocks: Vec<Block> = Vec::new();
    let mut lines = markdown.lines().peekable();
    // Front matter (`---` ... `---`), for GitHub Pages: its title only.
    if lines.peek().is_some_and(|line| line.trim() == "---") {
        lines.next();
        for line in lines.by_ref() {
            if line.trim() == "---" {
                break;
            }
            if let Some(value) = line.strip_prefix("title:") {
                title = Some(value.trim().trim_matches('"').to_string());
            }
        }
    }
    let mut paragraph: Vec<&str> = Vec::new();
    let flush = |paragraph: &mut Vec<&str>, blocks: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            blocks.push(block(Kind::Paragraph, &paragraph.join(" "), 0));
            paragraph.clear();
        }
    };
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            flush(&mut paragraph, &mut blocks);
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim().starts_with("```") {
                    break;
                }
                code.push(line);
            }
            blocks.push(Block { kind: Kind::Code, text: code.join("\n"), number: 0, link: None });
            continue;
        }
        if trimmed.is_empty() {
            flush(&mut paragraph, &mut blocks);
            continue;
        }
        // ![caption](images/file.jpg), on a line of its own.
        if let Some((caption, file)) = trimmed.strip_prefix("![").and_then(|rest| rest.strip_suffix(')')).and_then(|rest| rest.split_once("](")) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block { kind: Kind::Image, text: inline(caption).0, number: 0, link: Some(file.to_string()) });
            continue;
        }
        let heading = trimmed.chars().take_while(|&c| c == '#').count();
        if heading > 0 && trimmed[heading..].starts_with(' ') {
            flush(&mut paragraph, &mut blocks);
            let kind = match heading {
                1 => Kind::Title,
                2 => Kind::Heading,
                _ => Kind::Subheading,
            };
            let text = &trimmed[heading..];
            if kind == Kind::Title && title.is_none() {
                title = Some(inline(text).0);
            }
            blocks.push(block(kind, text, 0));
            continue;
        }
        if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(block(Kind::Bullet, item, 0));
            continue;
        }
        if let Some((number, item)) = numbered(trimmed) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(block(Kind::Step, item, number));
            continue;
        }
        if let Some(quote) = trimmed.strip_prefix('>') {
            flush(&mut paragraph, &mut blocks);
            blocks.push(block(Kind::Quote, quote, 0));
            continue;
        }
        // A list item's continued line.
        if line.starts_with("  ") && paragraph.is_empty() {
            if let Some(last) = blocks.last_mut().filter(|b| matches!(b.kind, Kind::Bullet | Kind::Step)) {
                let (text, link) = inline(trimmed);
                last.text = format!("{} {text}", last.text);
                last.link = last.link.take().or(link);
                continue;
            }
        }
        paragraph.push(trimmed);
    }
    flush(&mut paragraph, &mut blocks);
    (title, blocks)
}

fn block(kind: Kind, markdown: &str, number: u32) -> Block {
    let (text, link) = inline(markdown.trim());
    Block { kind, text, number, link }
}

/// "3. Do this" -> (3, "Do this").
fn numbered(line: &str) -> Option<(u32, &str)> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let rest = line[digits..].strip_prefix(". ")?;
    Some((line[..digits].parse().ok()?, rest))
}

/// `markdown` as plain text, and the first page it links to: `**bold**`,
/// `*em*` and `` `code` `` lose their marks, `[text](target)` keeps its
/// text.
pub fn inline(markdown: &str) -> (String, Option<String>) {
    let mut out = String::with_capacity(markdown.len());
    let mut link = None;
    let mut rest = markdown;
    while let Some(c) = rest.chars().next() {
        match c {
            '[' => {
                // [text](target)
                if let Some(close) = rest.find("](") {
                    if let Some(end) = rest[close + 2..].find(')') {
                        let text = &rest[1..close];
                        let target = &rest[close + 2..close + 2 + end];
                        if link.is_none() && target.ends_with(".md") && !target.contains("://") {
                            link = Some(target.to_string());
                        }
                        out.push_str(&inline(text).0);
                        rest = &rest[close + 3 + end..];
                        continue;
                    }
                }
                out.push('[');
            }
            '`' => {
                // A code span: as it is, backslashes and all.
                if let Some(end) = rest[1..].find('`') {
                    out.push_str(&rest[1..1 + end]);
                    rest = &rest[end + 2..];
                    continue;
                }
                // None closes it ("the ` key"): a backtick, as typed.
                out.push('`');
            }
            '*' => {}
            '\\' => {
                // An escaped character, as itself.
                if let Some(next) = rest[1..].chars().next() {
                    out.push(next);
                    rest = &rest[1 + next.len_utf8()..];
                    continue;
                }
                // At the very end, nothing to escape: as typed.
                out.push('\\');
            }
            _ => out.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    (out.trim().to_string(), link)
}

/// The pages whose text holds every word of `query` (case aside); all of
/// them for none.
pub fn search(pages: &[Page], query: &str) -> Vec<usize> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    pages
        .iter()
        .enumerate()
        .filter(|(_, page)| {
            let text = std::iter::once(page.title.as_str())
                .chain(page.blocks.iter().map(|b| b.text.as_str()))
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            words.iter().all(|word| text.contains(word))
        })
        .map(|(i, _)| i)
        .collect()
}

/// The window's state: the pages, those the search finds, the one showing.
pub struct Docs {
    pages: Vec<Page>,
    /// Pictures decoded so far, by path.
    pictures: RefCell<std::collections::HashMap<String, (slint::Image, f32, f32)>>,
    found: RefCell<Vec<usize>>,
    current: RefCell<usize>,
}

impl Docs {
    /// Wires `window`'s callbacks.
    pub fn wire(window: &DocsWindow) -> Rc<Self> {
        let pages = pages();
        let docs = Rc::new(Self {
            found: RefCell::new((0..pages.len()).collect()),
            pages,
            current: RefCell::new(0),
            pictures: RefCell::default(),
        });
        let weak = window.as_weak();
        {
            let docs = docs.clone();
            let weak = weak.clone();
            window.on_page_chosen(move |row| {
                let Some(window) = weak.upgrade() else { return };
                let page = docs.found.borrow().get(row.max(0) as usize).copied();
                if let Some(page) = page {
                    docs.show_page(&window, page);
                }
            });
        }
        {
            let docs = docs.clone();
            let weak = weak.clone();
            window.on_link_clicked(move |file| {
                let Some(window) = weak.upgrade() else { return };
                // To a section ("playback.md#crossfade"): its page.
                let file = file.split('#').next().unwrap_or_default();
                if let Some(page) = docs.pages.iter().position(|p| p.file == file) {
                    // The search would hide it: cleared.
                    window.set_search("".into());
                    *docs.found.borrow_mut() = (0..docs.pages.len()).collect();
                    docs.show_page(&window, page);
                }
            });
        }
        {
            let docs = docs.clone();
            let weak = weak.clone();
            window.on_search_edited(move |query| {
                let Some(window) = weak.upgrade() else { return };
                let found = search(&docs.pages, &query);
                let current = *docs.current.borrow();
                let page = if found.contains(&current) { Some(current) } else { found.first().copied() };
                *docs.found.borrow_mut() = found;
                match page {
                    Some(page) => docs.show_page(&window, page),
                    None => {
                        docs.show_list(&window, None);
                        window.set_page_title("Nothing found".into());
                        window.set_blocks(ModelRc::default());
                    }
                }
            });
        }
        window.on_online_clicked(|| crate::platform::open_url(ONLINE));
        {
            let weak = weak.clone();
            window.on_close_clicked(move || {
                if let Some(window) = weak.upgrade() {
                    let _ = window.hide();
                }
            });
        }
        docs.show_page(window, 0);
        docs
    }

    /// Opens the window on the page from `file` ("plugins.md").
    pub fn show_file(&self, window: &DocsWindow, file: &str) {
        if let Some(page) = self.pages.iter().position(|p| p.file == file) {
            window.set_search("".into());
            *self.found.borrow_mut() = (0..self.pages.len()).collect();
            self.show_page(window, page);
        }
        self.show(window);
    }

    /// Opens (or brings forward) the window.
    pub fn show(&self, window: &DocsWindow) {
        crate::platform::show_in_front(window.window());
        window.invoke_focus_search();
    }

    fn show_list(&self, window: &DocsWindow, selected: Option<usize>) {
        let found = self.found.borrow();
        let titles: Vec<SharedString> = found.iter().map(|&i| self.pages[i].title.as_str().into()).collect();
        let tags: Vec<SharedString> = found.iter().map(|&i| self.pages[i].tag.as_str().into()).collect();
        window.set_page_titles(ModelRc::from(Rc::new(VecModel::from(titles))));
        window.set_page_tags(ModelRc::from(Rc::new(VecModel::from(tags))));
        window.set_current_row(selected.and_then(|page| found.iter().position(|&i| i == page)).map_or(-1, |row| row as i32));
    }

    fn show_page(&self, window: &DocsWindow, page: usize) {
        let Some(shown) = self.pages.get(page) else { return };
        *self.current.borrow_mut() = page;
        self.show_list(window, Some(page));
        window.set_page_title(shown.title.as_str().into());
        window.set_page_tag(shown.tag.as_str().into());
        let blocks: Vec<DocBlock> = shown
            .blocks
            .iter()
            .map(|b| {
                let (picture, picture_width, ratio) = match (b.kind, &b.link) {
                    (Kind::Image, Some(path)) => {
                        let mut pictures = self.pictures.borrow_mut();
                        if !pictures.contains_key(path) {
                            match picture(path) {
                                Some(decoded) => {
                                    pictures.insert(path.clone(), decoded);
                                }
                                None => tracing::warn!("docs: no picture {path}"),
                            }
                        }
                        pictures.get(path).cloned().unwrap_or_default()
                    }
                    _ => Default::default(),
                };
                DocBlock {
                    kind: b.kind.id().into(),
                    text: b.text.as_str().into(),
                    number: b.number as i32,
                    link: if b.kind == Kind::Image { Default::default() } else { b.link.clone().unwrap_or_default().into() },
                    picture,
                    picture_width,
                    ratio,
                }
            })
            .collect();
        window.set_blocks(ModelRc::from(Rc::new(VecModel::from(blocks))));
        window.invoke_scroll_to_top();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_reads_as_blocks() {
        let (title, blocks) = parse(
            "---\ntitle: The Guide\n---\n\n# Big\n\nOne **bold** line\nand `more`.\n\n## Part\n\n- A [link](themes.md) here\n  continued\n2. Step two\n\n```\ncode {\n  x\n}\n```\n> quoted\n",
        );
        assert_eq!(title.as_deref(), Some("The Guide"));
        let kinds: Vec<Kind> = blocks.iter().map(|b| b.kind).collect();
        assert_eq!(kinds, [Kind::Title, Kind::Paragraph, Kind::Heading, Kind::Bullet, Kind::Step, Kind::Code, Kind::Quote]);
        assert_eq!(blocks[1].text, "One bold line and more.");
        assert_eq!(blocks[3].text, "A link here continued");
        assert_eq!(blocks[3].link.as_deref(), Some("themes.md"));
        assert_eq!((blocks[4].number, blocks[4].text.as_str()), (2, "Step two"));
        assert_eq!(blocks[5].text, "code {\n  x\n}");
        assert_eq!(blocks[6].text, "quoted");
    }

    #[test]
    fn the_plugin_guide_is_tagged_for_developers() {
        let pages = pages();
        let plugins = pages.iter().find(|p| p.file == "plugins.md").unwrap();
        assert_eq!(plugins.tag, "DEV");
        let for_developers = ["plugins.md", "skins.md", "testing.md", "developers.md"];
        assert!(pages.iter().filter(|p| !for_developers.contains(&p.file)).all(|p| p.tag.is_empty()));
        assert!(pages.iter().filter(|p| for_developers.contains(&p.file)).all(|p| p.tag == "DEV"));
        assert_eq!(front_matter("no front matter"), Vec::new());
    }

    #[test]
    fn a_page_without_front_matter_is_titled_by_its_heading() {
        assert_eq!(parse("# Hello *there*\n\ntext").0.as_deref(), Some("Hello there"));
    }

    #[test]
    fn links_off_site_are_text_only() {
        let (text, link) = inline("See [the releases](https://example.com/x.md) or [themes](themes.md).");
        assert_eq!(text, "See the releases or themes.");
        assert_eq!(link.as_deref(), Some("themes.md"));
        assert_eq!(inline("a [b] c").0, "a [b] c");
        assert_eq!(inline("C:\\\\Users").0, "C:\\Users");
        assert_eq!(inline("in `%APPDATA%\\Openbar5000` and `*`").0, "in %APPDATA%\\Openbar5000 and *");
    }

    #[test]
    fn every_page_reads_and_every_link_leads_somewhere() {
        let pages = pages();
        assert_eq!(pages.len(), SOURCES.len());
        for page in &pages {
            assert!(!page.title.is_empty(), "{} has no title", page.file);
            assert!(!page.blocks.is_empty(), "{} is empty", page.file);
            // (A picture's link is its file: see the picture test.)
            for block in page.blocks.iter().filter(|b| b.kind != Kind::Image) {
                if let Some(link) = &block.link {
                    assert!(pages.iter().any(|p| p.file == link), "{} links to missing {link}", page.file);
                }
            }
        }
    }

    #[test]
    fn every_docs_file_is_built_in() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".md") {
                assert!(SOURCES.iter().any(|(file, _)| *file == name), "docs/{name} isn't in the app's SOURCES");
            }
        }
    }

    #[test]
    fn a_picture_line_is_a_picture_with_its_caption() {
        let (_, blocks) = parse("Before.\n![The **main** window](images/player.jpg)\nAfter.\n\n![broken(x.jpg)\n");
        let kinds: Vec<Kind> = blocks.iter().map(|b| b.kind).collect();
        assert_eq!(kinds, [Kind::Paragraph, Kind::Image, Kind::Paragraph, Kind::Paragraph]);
        assert_eq!(blocks[1].text, "The main window");
        assert_eq!(blocks[1].link.as_deref(), Some("images/player.jpg"));
        assert_eq!(blocks[2].text, "After.");
        // Not a whole picture line: just text.
        assert_eq!(blocks[3].text, "![broken(x.jpg)");
    }

    #[test]
    fn every_picture_is_built_in_decodes_and_is_used() {
        let shown: std::collections::HashSet<String> = pages()
            .iter()
            .flat_map(|p| p.blocks.iter().filter(|b| b.kind == Kind::Image).map(|b| b.link.clone().unwrap()))
            .collect();
        for path in &shown {
            let (_, width, ratio) = picture(path).unwrap_or_else(|| panic!("{path} isn't built in, or doesn't decode"));
            assert!(width >= 300.0 && ratio > 0.1 && ratio < 2.0, "{path}: {width} wide, {ratio}");
        }
        for (path, _) in IMAGES {
            assert!(shown.contains(*path), "{path} is built in but no page shows it");
        }
        // And every file in docs/images is one of them.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/images");
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = format!("images/{}", entry.unwrap().file_name().to_string_lossy());
            assert!(IMAGES.iter().any(|(p, _)| *p == name), "{name} isn't built in");
        }
    }

    #[test]
    fn search_finds_pages_by_every_word() {
        let pages = pages();
        let found = search(&pages, "example CSS");
        assert!(found.iter().any(|&i| pages[i].file == "themes.md"));
        assert_eq!(search(&pages, "").len(), pages.len());
        assert!(search(&pages, "zzzz-nothing").is_empty());
    }

    #[test]
    fn code_escapes_and_links_in_running_text() {
        assert_eq!(inline("Press `Ctrl+\\` then \\*not bold\\*").0, "Press Ctrl+\\ then *not bold*");
        // Unclosed: shown as typed.
        assert_eq!(inline("a `b and [c").0, "a `b and [c");
        assert_eq!(inline("ends with \\").0, "ends with \\");
        let (text, link) = inline("See [the **themes**](themes.md) and [more](plugins.md).");
        assert_eq!(text, "See the themes and more.");
        assert_eq!(link.as_deref(), Some("themes.md"), "the first page linked");
        // Every kind has the id the window draws it by.
        for (kind, id) in [
            (Kind::Title, "title"),
            (Kind::Heading, "heading"),
            (Kind::Subheading, "subheading"),
            (Kind::Paragraph, "paragraph"),
            (Kind::Bullet, "bullet"),
            (Kind::Step, "step"),
            (Kind::Quote, "quote"),
            (Kind::Code, "code"),
            (Kind::Image, "image"),
        ] {
            assert_eq!(kind.id(), id);
        }
        // A line indented under a paragraph (not a list) joins it.
        let (_, blocks) = parse("Some text\n  more of it\n\n### Small\n");
        assert_eq!(blocks[0].text, "Some text more of it");
        assert_eq!(blocks[1].kind, Kind::Subheading);
    }

    #[test]
    fn the_window_finds_pages_follows_links_and_closes() {
        use slint::{ComponentHandle, Model};
        crate::app_tests::test_backend();
        let window = DocsWindow::new().unwrap();
        let docs = Docs::wire(&window);
        let titles = || window.get_page_titles().iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let all = titles().len();
        assert_eq!(all, docs.pages.len());
        assert_eq!(window.get_page_title(), docs.pages[0].title);
        // Searching narrows the list, keeping the page shown if it's found.
        window.invoke_search_edited("equalizer".into());
        assert!(titles().len() < all && !titles().is_empty(), "{:?}", titles());
        let shown = window.get_page_title().to_string();
        assert!(titles().contains(&shown));
        window.invoke_page_chosen(titles().len() as i32 - 1);
        window.invoke_page_chosen(-5);
        window.invoke_page_chosen(999);
        // Nothing found: said so, no page.
        window.invoke_search_edited("zzzz-nothing-like-it".into());
        assert_eq!(window.get_page_title(), "Nothing found");
        assert_eq!(window.get_blocks().row_count(), 0);
        // A link: its page, the search cleared so it's listed.
        window.invoke_link_clicked("plugins.md".into());
        let plugins = docs.pages.iter().find(|p| p.file == "plugins.md").unwrap();
        assert_eq!(window.get_page_title(), plugins.title);
        assert_eq!(titles().len(), all);
        assert_eq!(window.get_search(), "");
        window.invoke_link_clicked("no-such-page.md".into());
        assert_eq!(window.get_page_title(), plugins.title);
        // A link to a section opens its page.
        window.invoke_link_clicked("playback.md#crossfade".into());
        let playback = docs.pages.iter().find(|p| p.file == "playback.md").unwrap();
        assert_eq!(window.get_page_title(), playback.title);
        window.invoke_link_clicked("plugins.md".into());
        // Opened on a page by name, then closed.
        docs.show_file(&window, "themes.md");
        assert!(window.window().is_visible());
        assert_eq!(window.get_page_title(), docs.pages.iter().find(|p| p.file == "themes.md").unwrap().title);
        docs.show_file(&window, "missing.md");
        window.invoke_close_clicked();
        assert!(!window.window().is_visible());
        // Every page drawn, pictures and all, without a panic.
        for page in 0..docs.pages.len() {
            window.invoke_page_chosen(page as i32);
            assert!(window.get_blocks().row_count() > 0, "{}", docs.pages[page].file);
        }
    }
}
