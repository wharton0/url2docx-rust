use anyhow::{anyhow, Result};
use regex::Regex;
use reqwest::Client;
use scraper::{Html, Selector};
use serde_json::Value as JsonValue;
use std::io::{self, Write};
use std::time::Duration;

// 用于Word文档生成的简化结构
#[derive(Default)]
struct DocxDocument {
    paragraphs: Vec<Paragraph>,
}

#[derive(Default)]
struct Paragraph {
    runs: Vec<Run>,
    style: ParagraphStyle,
}

#[derive(Default)]
struct Run {
    text: String,
    formatting: RunFormatting,
    // optional image payload: (bytes, extension)
    image: Option<(Vec<u8>, String)>,
    size: Option<u32>, // font size in half-points (w:sz expects half-points)
}

#[derive(Default)]
struct ParagraphStyle {
    is_heading: bool,
    heading_level: u8,
    // is_list removed (unused)
    is_quote: bool,
}

#[derive(Default)]
struct RunFormatting {
    bold: bool,
    italic: bool,
    underline: bool,
    code: bool,
}

// small in-memory DOCX model and helpers

const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

// Hardcoded default Chrome path for Windows (change this to your installed path if needed)
const DEFAULT_CHROME_PATH: &str = r"C:\1.software\Thorium_AVX2_130.0.6723.174\BIN\thorium.exe";

// 配置结构
#[derive(Debug, Clone)]
#[allow(dead_code)]
struct Config {
    chrome_binary_path: Option<String>,
    chromedriver_path: Option<String>,
    timeout_seconds: u64,
    max_scroll_attempts: u32,
    enable_images: bool,
}

// Options passed into DOCX generation to avoid long parameter lists
#[derive(Clone)]
struct DocxOptions {
    enable_images: bool,
    author: Option<String>,
    date: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        // Read optional environment variables (useful), otherwise fall back to a hardcoded path
        let chrome_bin = std::env::var("CHROME_BINARY_PATH")
            .ok()
            .or_else(|| Some(DEFAULT_CHROME_PATH.to_string()));
        let chromedriver = std::env::var("CHROMEDRIVER_PATH").ok();
        Self {
            // chrome_binary_path will now default to DEFAULT_CHROME_PATH when env var not provided
            chrome_binary_path: chrome_bin,
            chromedriver_path: chromedriver,
            timeout_seconds: 30,
            max_scroll_attempts: 3,
            enable_images: true,
        }
    }
}

// 简单的内容提取器：根据常见容器（article/main/#content/body）抽取主要内容
struct ContentExtractor {
    document: Html,
}

impl ContentExtractor {
    fn new(html: &str, _base_url: &str) -> Self {
        Self {
            document: Html::parse_document(html),
        }
    }

    fn extract_title(&self) -> String {
        if let Ok(sel) = Selector::parse("title") {
            if let Some(el) = self.document.select(&sel).next() {
                return el.text().collect::<String>().trim().to_string();
            }
        }
        if let Ok(sel) = Selector::parse("h1") {
            if let Some(el) = self.document.select(&sel).next() {
                return el.text().collect::<String>().trim().to_string();
            }
        }
        String::new()
    }

    fn extract_author(&self) -> Option<String> {
        // Common meta tags
        let meta_keys = [
            "meta[name=author]",
            "meta[property=article:author]",
            "meta[name=byl]",
            "meta[name=dc.creator]",
        ];
        for key in &meta_keys {
            if let Ok(sel) = Selector::parse(key) {
                if let Some(el) = self.document.select(&sel).next() {
                    if let Some(v) = el.value().attr("content") {
                        let s = v.trim();
                        if !s.is_empty() {
                            return Some(s.to_string());
                        }
                    }
                }
            }
        }

        // Common selectors
        let sel_list = [
            ".author",
            ".byline",
            "[rel=author]",
            ".author-name",
            ".post-author",
            ".article-author",
        ];
        for s in &sel_list {
            if let Ok(sel) = Selector::parse(s) {
                if let Some(el) = self.document.select(&sel).next() {
                    let text = el.text().collect::<String>().trim().to_string();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
        }

        // Try JSON-LD
        if let Ok(sel) = Selector::parse("script[type=\"application/ld+json\"]") {
            for el in self.document.select(&sel) {
                let txt = el.text().collect::<String>();
                if let Ok(j) = serde_json::from_str::<serde_json::Value>(&txt) {
                    // try common shapes
                    if let Some(author) = j.pointer("/author/name").and_then(|v| v.as_str()) {
                        let s = author.trim();
                        if !s.is_empty() {
                            return Some(s.to_string());
                        }
                    }
                    if let Some(author) = j.pointer("/author").and_then(|v| v.as_str()) {
                        let s = author.trim();
                        if !s.is_empty() {
                            return Some(s.to_string());
                        }
                    }
                    if let Some(author) = j
                        .get("author")
                        .and_then(|v| v.get(0))
                        .and_then(|v| v.get("name"))
                        .and_then(|v| v.as_str())
                    {
                        let s = author.trim();
                        if !s.is_empty() {
                            return Some(s.to_string());
                        }
                    }
                }
            }
        }

        // Fallback: look for author within up to 5 non-empty text lines after the title
        if let Ok(title_sel) = Selector::parse("h1, .post-title, .entry-title") {
            if let Some(title_el) = self.document.select(&title_sel).next() {
                if let Ok(all_sel) = Selector::parse("body *") {
                    let elems: Vec<_> = self.document.select(&all_sel).collect();
                    // find index of title element by comparing HTML
                    if let Some(pos) = elems.iter().position(|e| e.html() == title_el.html()) {
                        let by_re = Regex::new(r"(?i)^\s*by\b\s*(.+)").unwrap();
                        let mut lines_seen = 0usize;
                        let mut first_candidate: Option<String> = None;
                        for e in elems.iter().skip(pos + 1) {
                            let raw = e.text().collect::<String>().replace('\r', "");
                            let parts: Vec<&str> = raw
                                .split('\n')
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .collect();
                            for part in parts {
                                lines_seen += 1;
                                // record first non-empty line as fallback candidate
                                if first_candidate.is_none() {
                                    first_candidate = Some(part.to_string());
                                }
                                // check line text for "By ..."
                                if let Some(caps) = by_re.captures(part) {
                                    if let Some(m) = caps.get(1) {
                                        let s = m.as_str().trim();
                                        if !s.is_empty() {
                                            return Some(s.to_string());
                                        }
                                    }
                                }
                                // check the element's classes (only once per element)
                                if let Some(cls) = e.value().attr("class") {
                                    let cls = cls.to_lowercase();
                                    if cls.contains("author")
                                        || cls.contains("byline")
                                        || cls.contains("writer")
                                    {
                                        let txt = part.trim().to_string();
                                        if !txt.is_empty() {
                                            return Some(txt);
                                        }
                                    }
                                }
                                if lines_seen >= 5 {
                                    break;
                                }
                            }
                            if lines_seen >= 5 {
                                break;
                            }
                        }
                        if let Some(c) = first_candidate {
                            // cleanup: split by common separators and prefer the first non-date segment
                            let mut s = c.clone();
                            // split on common separators and take the first non-empty part
                            for sep in ["|", "—", "–", "-", "·", "•"].iter() {
                                if s.contains(sep) {
                                    if let Some(part) =
                                        s.split(sep).map(|p| p.trim()).find(|p| !p.is_empty())
                                    {
                                        s = part.to_string();
                                    }
                                }
                            }
                            // remove trailing date patterns like "August 19th, 2025" or "2025-08-19"
                            let date_re = Regex::new(r"(?i)(\d{4}-\d{1,2}-\d{1,2})|((Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec)[a-z]*\s+\d{1,2}(st|nd|rd|th)?,?\s*\d{0,4})").unwrap();
                            let cleaned = date_re.replace_all(&s, "").to_string();
                            // trim separators and whitespace
                            let cleaned = cleaned
                                .trim()
                                .trim_matches(|c: char| {
                                    c == ','
                                        || c == ':'
                                        || c == '|'
                                        || c == '-'
                                        || c == '—'
                                        || c == '•'
                                })
                                .trim()
                                .to_string();
                            if !cleaned.is_empty() {
                                return Some(cleaned);
                            } else {
                                return Some(c);
                            }
                        }
                    }
                }
            }
        }

        None
    }

    fn extract_date(&self) -> Option<String> {
        // Common meta tags for published date
        let meta_keys = [
            "meta[property=article:published_time]",
            "meta[name=pubdate]",
            "meta[name=date]",
            "meta[itemprop=datePublished]",
        ];
        for key in &meta_keys {
            if let Ok(sel) = Selector::parse(key) {
                if let Some(el) = self.document.select(&sel).next() {
                    if let Some(v) = el.value().attr("content") {
                        let s = v.trim();
                        if !s.is_empty() {
                            return Some(s.to_string());
                        }
                    }
                }
            }
        }

        if let Ok(sel) =
            Selector::parse("time[datetime], .date, .publish-date, [itemprop=datePublished]")
        {
            if let Some(el) = self.document.select(&sel).next() {
                let s = el.text().collect::<String>().trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }

        // JSON-LD
        if let Ok(sel) = Selector::parse("script[type=\"application/ld+json\"]") {
            for el in self.document.select(&sel) {
                let txt = el.text().collect::<String>();
                if let Ok(j) = serde_json::from_str::<serde_json::Value>(&txt) {
                    if let Some(dt) = j.pointer("/datePublished").and_then(|v| v.as_str()) {
                        let s = dt.trim();
                        if !s.is_empty() {
                            return Some(s.to_string());
                        }
                    }
                    if let Some(dt) = j.get("datePublished").and_then(|v| v.as_str()) {
                        let s = dt.trim();
                        if !s.is_empty() {
                            return Some(s.to_string());
                        }
                    }
                }
            }
        }

        // Fallback: look for date within up to 5 non-empty text lines after the title
        if let Ok(title_sel) = Selector::parse("h1, .post-title, .entry-title") {
            if let Some(title_el) = self.document.select(&title_sel).next() {
                if let Ok(all_sel) = Selector::parse("body *") {
                    let elems: Vec<_> = self.document.select(&all_sel).collect();
                    if let Some(pos) = elems.iter().position(|e| e.html() == title_el.html()) {
                        let date_re = Regex::new(r"(?i)(\d{4}-\d{1,2}-\d{1,2})|((Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec)[a-z]*\s+\d{1,2},?\s*\d{0,4})").unwrap();
                        let mut lines_seen = 0usize;
                        for e in elems.iter().skip(pos + 1) {
                            // check time[datetime] first
                            if e.value().name() == "time" {
                                if let Some(dt) = e.value().attr("datetime") {
                                    let s = dt.trim();
                                    if !s.is_empty() {
                                        return Some(s.to_string());
                                    }
                                }
                            }
                            let raw = e.text().collect::<String>().replace('\r', "");
                            let parts: Vec<&str> = raw
                                .split('\n')
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .collect();
                            for part in parts {
                                lines_seen += 1;
                                if let Some(cls) = e.value().attr("class") {
                                    let cls = cls.to_lowercase();
                                    if cls.contains("date")
                                        || cls.contains("time")
                                        || cls.contains("publish")
                                    {
                                        let txt = part.trim().to_string();
                                        if !txt.is_empty() {
                                            return Some(txt);
                                        }
                                    }
                                }
                                if let Some(caps) = date_re.captures(part) {
                                    if let Some(m) = caps.get(0) {
                                        let s = m.as_str().trim();
                                        if !s.is_empty() {
                                            return Some(s.to_string());
                                        }
                                    }
                                }
                                if lines_seen >= 5 {
                                    break;
                                }
                            }
                            if lines_seen >= 5 {
                                break;
                            }
                        }
                    }
                }
            }
        }

        None
    }

    fn extract_main_content(&self) -> Result<String, anyhow::Error> {
        if let Ok(sel) = Selector::parse("article") {
            if let Some(el) = self.document.select(&sel).next() {
                return Ok(el.html());
            }
        }
        if let Ok(sel) = Selector::parse("main") {
            if let Some(el) = self.document.select(&sel).next() {
                return Ok(el.html());
            }
        }
        if let Ok(sel) = Selector::parse("#content") {
            if let Some(el) = self.document.select(&sel).next() {
                return Ok(el.html());
            }
        }
        if let Ok(sel) = Selector::parse("body") {
            if let Some(el) = self.document.select(&sel).next() {
                return Ok(el.html());
            }
        }
        Ok(self.document.html())
    }
}

#[tokio::main]
async fn main() -> Result<(), anyhow::Error> {
    println!("{}", "=".repeat(50));
    println!("网页内容提取工具 (Rust版本 v1.0)");
    println!("{}", "=".repeat(50));

    let client = Client::new();

    loop {
        print!("\n请输入要提取的网页 URL（输入 'q' 退出）：");
        io::stdout().flush().unwrap();

        let mut input = String::new();
        io::stdin().read_line(&mut input).unwrap();
        let input = input.trim();

        if input.to_lowercase() == "q"
            || input.to_lowercase() == "quit"
            || input.to_lowercase() == "exit"
        {
            break;
        }

        let url = if input.starts_with("http://") || input.starts_with("https://") {
            input.to_string()
        } else {
            format!("https://{}", input)
        };

        match process_url(&url, &client).await {
            Ok(_) => println!("✅ 处理完成！"),
            Err(e) => println!("❌ 发生错误: {}", e),
        }
    }

    println!("\n程序退出。");
    Ok(())
}

async fn process_url(url: &str, client: &Client) -> Result<(), anyhow::Error> {
    let config = Config::default();

    println!("[Info] 正在获取网页内容...");

    // Try headless Chrome with a timeout; if it errors or times out, fall back to reqwest
    let timeout_duration = Duration::from_secs(config.timeout_seconds);
    let chrome_result =
        tokio::time::timeout(timeout_duration, fetch_html_with_selenium(url, &config)).await;
    let html = match chrome_result {
        Ok(Ok(html)) => {
            println!("[Info] 使用Chrome引擎成功获取动态内容");
            html
        }
        Ok(Err(e)) => {
            println!(
                "[Warning] Chrome获取失败: {}\n[Info] 降级使用基础HTTP引擎...",
                e
            );
            fetch_html_with_reqwest(url, client).await?
        }
        Err(_) => {
            println!(
                "[警告] Chrome 获取超时 ({}s)，降级使用基础HTTP引擎...",
                config.timeout_seconds
            );
            fetch_html_with_reqwest(url, client).await?
        }
    };

    println!("[Info] 正在提取主要内容...");
    let extractor = ContentExtractor::new(&html, url);
    let title = extractor.extract_title();
    let main_content = extractor.extract_main_content()?;

    println!("提取到标题: {}", title);

    let _author = extractor.extract_author();
    let _date = extractor.extract_date();
    println!("提取到作者: {:?}", _author);
    println!("提取到日期: {:?}", _date);

    let filename = suggest_filename(&title);
    println!("输出文件: {}", filename);

    println!("[Info] 正在生成Word文档...");
    let opts = DocxOptions {
        enable_images: config.enable_images,
        author: _author.clone(),
        date: _date.clone(),
    };
    html_to_docx(&main_content, &filename, &title, url, client, &opts).await?;

    println!(
        "✅ 成功导出：{}",
        std::fs::canonicalize(&filename)?.display()
    );
    Ok(())
}

async fn fetch_html_with_selenium(url: &str, config: &Config) -> Result<String, anyhow::Error> {
    // Run the headless_chrome blocking calls in a spawn_blocking closure so
    // we don't block the async runtime. This requires the `selenium` feature
    // (which enables `headless_chrome`) in Cargo.toml.
    let url = url.to_string();
    let chrome_path = config.chrome_binary_path.clone();
    let timeout = config.timeout_seconds;
    let _max_scroll = config.max_scroll_attempts;

    let join_handle = tokio::task::spawn_blocking(move || -> Result<String, anyhow::Error> {
        use headless_chrome::{Browser, LaunchOptionsBuilder};

        let mut binding = LaunchOptionsBuilder::default();
        let mut builder = binding.headless(true).window_size(Some((1920, 1080)));

        if let Some(path) = chrome_path {
            builder = builder.path(Some(path.into()));
        }

        let launch_options = builder.build()?;
        let browser = Browser::new(launch_options)?;
        let tab = browser.new_tab()?;

        tab.set_default_timeout(std::time::Duration::from_secs(timeout));
        tab.navigate_to(&url)?;
        tab.wait_until_navigated()?;

        // Wait until document.readyState == 'complete' or until timeout
        let poll_interval_ms = 200u64;
        let max_wait_ms = timeout.saturating_mul(1000);
        let mut waited = 0u64;
        loop {
            if let Ok(eval) = tab.evaluate("document.readyState", false) {
                if let Some(JsonValue::String(s)) = eval.value {
                    if s == "complete" {
                        break;
                    }
                }
            }
            if waited >= max_wait_ms {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(poll_interval_ms));
            waited += poll_interval_ms;
        }

        // Single scroll to trigger lazy-loading, then short polling to allow dynamic content to load
        let _ = tab.evaluate("window.scrollTo(0, document.body.scrollHeight);", false);
        let mut post_wait = 0u64;
        let post_max = 2000u64; // 2s max for post-scroll checks
        while post_wait < post_max {
            if let Ok(eval) = tab.evaluate("document.readyState", false) {
                if let Some(JsonValue::String(s)) = eval.value {
                    if s == "complete" {
                        break;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(poll_interval_ms));
            post_wait += poll_interval_ms;
        }

        let _ = tab.evaluate("window.scrollTo(0, 0);", false);

        let html = tab.get_content()?;
        Ok(html)
    });

    // Await the blocking task and propagate errors
    let html = join_handle
        .await
        .map_err(|e| anyhow!("Chrome task join error: {}", e))??;
    Ok(html)
}

async fn fetch_html_with_reqwest(url: &str, client: &Client) -> Result<String, anyhow::Error> {
    let response = client
        .get(url)
        .header("User-Agent", DEFAULT_USER_AGENT)
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?;

    let html = response.text().await?;
    Ok(html)
}

// duplicate helper functions removed; use ContentExtractor directly where needed

fn suggest_filename(title: &str) -> String {
    let base = if title.is_empty() { "webpage" } else { title };

    // 清理文件名中的非法字符
    let re = Regex::new(r#"[\\/:*?"<>|]+"#).unwrap();
    let clean_name = re.replace_all(base, "_");

    let re_spaces = Regex::new(r"\s+").unwrap();
    let clean_name = re_spaces.replace_all(&clean_name, "_");

    // 限制长度
    let mut final_name = clean_name.trim_matches('_').to_string();
    if final_name.len() > 80 {
        final_name = final_name[..80].trim_matches('_').to_string();
    }

    format!("{}.docx", final_name)
}

async fn html_to_docx(
    html: &str,
    filename: &str,
    title: &str,
    base_url: &str,
    client: &Client,
    opts: &DocxOptions,
) -> Result<(), anyhow::Error> {
    let mut doc = DocxDocument {
        paragraphs: Vec::new(),
    };

    // 添加标题
    if !title.is_empty() {
        doc.paragraphs.push(Paragraph {
            runs: vec![Run {
                image: None,
                text: title.to_string(),
                formatting: RunFormatting {
                    bold: true,
                    ..Default::default()
                },
                size: Some(40),
            }],
            style: ParagraphStyle {
                is_heading: true,
                heading_level: 1,
                ..Default::default()
            },
        });

        // 添加作者和日期（如果有） — 各自占一行，不带标签
        if let Some(a) = opts.author.clone() {
            let t = a.trim();
            if !t.is_empty() {
                doc.paragraphs.push(Paragraph {
                    runs: vec![Run {
                        image: None,
                        text: t.to_string(),
                        formatting: RunFormatting {
                            italic: true,
                            ..Default::default()
                        },
                        size: None,
                    }],
                    style: Default::default(),
                });
            }
        }
        if let Some(d) = opts.date.clone() {
            let t = d.trim();
            if !t.is_empty() {
                doc.paragraphs.push(Paragraph {
                    runs: vec![Run {
                        image: None,
                        text: t.to_string(),
                        formatting: RunFormatting {
                            italic: true,
                            ..Default::default()
                        },
                        size: None,
                    }],
                    style: Default::default(),
                });
            }
        }
    }

    // 添加来源URL
    doc.paragraphs.push(Paragraph {
        runs: vec![Run {
            image: None,
            text: format!("From: {}", base_url),
            formatting: RunFormatting {
                italic: true,
                ..Default::default()
            },
            size: None,
        }],
        style: Default::default(),
    });

    // 解析HTML并转换为Word内容
    let document = Html::parse_document(html);
    parse_html_to_docx(&document, &mut doc, base_url, client, title, opts).await?;
    // Fallback: if parser produced no paragraphs, add raw text to ensure DOCX contains content
    if doc.paragraphs.is_empty() {
        let raw_text = document.root_element().text().collect::<String>();
        if !raw_text.trim().is_empty() {
            doc.paragraphs.push(Paragraph {
                runs: vec![Run {
                    image: None,
                    text: raw_text.trim().to_string(),
                    formatting: Default::default(),
                    size: None,
                }],
                style: Default::default(),
            });
        }
    }

    // 生成简化的Word文档内容
    write_simple_docx(&doc, filename)?;

    Ok(())
}

async fn parse_html_to_docx(
    document: &Html,
    doc: &mut DocxDocument,
    base_url: &str,
    client: &Client,
    title: &str,
    opts: &DocxOptions,
) -> Result<(), anyhow::Error> {
    // Iterate elements in document order and handle tags as encountered
    let any_selector = Selector::parse("*").unwrap();
    for element in document.select(&any_selector) {
        let tag = element.value().name();

        match tag {
            "p" => {
                let text = element.text().collect::<String>();
                if !text.trim().is_empty() {
                    doc.paragraphs.push(Paragraph {
                        runs: vec![Run {
                            image: None,
                            text: text.trim().to_string(),
                            formatting: Default::default(),
                            size: None,
                        }],
                        style: Default::default(),
                    });
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let text = element.text().collect::<String>().trim().to_string();
                if !text.is_empty() {
                    // skip if this heading matches the already-added title
                    if !title.is_empty() && text == title.trim() {
                        continue;
                    }
                    let level = match tag {
                        "h1" => 1,
                        "h2" => 2,
                        "h3" => 3,
                        "h4" => 4,
                        "h5" => 5,
                        _ => 6,
                    };
                    doc.paragraphs.push(Paragraph {
                        runs: vec![Run {
                            image: None,
                            text,
                            formatting: RunFormatting {
                                bold: true,
                                ..Default::default()
                            },
                            size: None,
                        }],
                        style: ParagraphStyle {
                            is_heading: true,
                            heading_level: level,
                            ..Default::default()
                        },
                    });
                }
            }
            "li" => {
                let text = element.text().collect::<String>();
                if !text.trim().is_empty() {
                    // determine parent list type
                    let is_numbered = element
                        .parent()
                        .and_then(|p| p.value().as_element())
                        .is_some_and(|pe| pe.name() == "ol");
                    let prefix = if is_numbered {
                        format!("{}. ", 1)
                    } else {
                        "• ".to_string()
                    };
                    doc.paragraphs.push(Paragraph {
                        runs: vec![Run {
                            image: None,
                            text: format!("{}{}", prefix, text.trim()),
                            formatting: Default::default(),
                            size: None,
                        }],
                        style: Default::default(),
                    });
                }
            }
            "blockquote" => {
                let text = element.text().collect::<String>();
                if !text.trim().is_empty() {
                    doc.paragraphs.push(Paragraph {
                        runs: vec![Run {
                            image: None,
                            text: text.trim().to_string(),
                            formatting: RunFormatting {
                                italic: true,
                                ..Default::default()
                            },
                            size: None,
                        }],
                        style: ParagraphStyle {
                            is_quote: true,
                            ..Default::default()
                        },
                    });
                }
            }
            "pre" => {
                let text = element.text().collect::<String>();
                if !text.trim().is_empty() {
                    doc.paragraphs.push(Paragraph {
                        runs: vec![Run {
                            image: None,
                            text: text.trim().to_string(),
                            formatting: RunFormatting {
                                code: true,
                                ..Default::default()
                            },
                            size: None,
                        }],
                        style: Default::default(),
                    });
                }
            }
            "img" => {
                if let Some(src) = element.value().attr("src") {
                    let alt = element.value().attr("alt").unwrap_or("图片");

                    // resolve URL
                    let full_url = if src.starts_with("http") {
                        src.to_string()
                    } else if src.starts_with("//") {
                        format!("https:{}", src)
                    } else if let Ok(base) = url::Url::parse(base_url) {
                        base.join(src)
                            .map(|u| u.to_string())
                            .unwrap_or_else(|_| src.to_string())
                    } else {
                        src.to_string()
                    };

                    let mut run = Run {
                        image: None,
                        text: alt.to_string(),
                        formatting: RunFormatting {
                            italic: true,
                            ..Default::default()
                        },
                        size: None,
                    };

                    if opts.enable_images {
                        if let Ok(resp_send) = client
                            .get(&full_url)
                            .header("User-Agent", DEFAULT_USER_AGENT)
                            .timeout(Duration::from_secs(15))
                            .send()
                            .await
                        {
                            if let Ok(resp_status) = resp_send.error_for_status() {
                                // capture content-type before consuming the body
                                let content_type = resp_status
                                    .headers()
                                    .get(reqwest::header::CONTENT_TYPE)
                                    .and_then(|v| v.to_str().ok())
                                    .map(|s| s.to_string());
                                if let Ok(bytes) = resp_status.bytes().await {
                                    let b = bytes.to_vec();
                                    if b.len() > 128 {
                                        let ext = content_type
                                            .as_deref()
                                            .and_then(|ct| {
                                                if ct.contains("png") {
                                                    Some("png")
                                                } else if ct.contains("jpeg") || ct.contains("jpg")
                                                {
                                                    Some("jpg")
                                                } else if ct.contains("gif") {
                                                    Some("gif")
                                                } else {
                                                    None
                                                }
                                            })
                                            .map(|s| s.to_string())
                                            .or_else(|| {
                                                src.split('.').last().map(|s| s.to_string())
                                            })
                                            .unwrap_or_else(|| "png".to_string());
                                        run.image = Some((b, ext));
                                    }
                                }
                            }
                        }
                    }

                    doc.paragraphs.push(Paragraph {
                        runs: vec![run],
                        style: ParagraphStyle {
                            ..Default::default()
                        },
                    });
                }
            }
            _ => {}
        }
    }

    Ok(())
}

fn write_simple_docx(doc: &DocxDocument, filename: &str) -> Result<(), anyhow::Error> {
    // simple XML escaping helper
    fn xml_escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }

    // Build a minimal document.xml with paragraphs and collect images
    let mut body = String::new();
    // collected images: (media_filename, bytes, content_type, rId)
    let mut images: Vec<(String, Vec<u8>, String, String)> = Vec::new();
    let mut next_image_index: usize = 1;

    for paragraph in &doc.paragraphs {
        // paragraph properties
        let mut p_props = String::new();
        if paragraph.style.is_heading {
            p_props.push_str(&format!(
                "<w:pPr><w:pStyle w:val=\"Heading{}\"/></w:pPr>",
                paragraph.style.heading_level.max(1)
            ));
        } else if paragraph.style.is_quote {
            p_props.push_str("<w:pPr><w:jc w:val=\"center\"/></w:pPr>");
        }

        // assemble runs for this paragraph
        let mut runs_xml = String::new();
        for run in &paragraph.runs {
            // If this run contains an image, create drawing XML and register the media
            if let Some((ref bytes, ref ext)) = run.image {
                let ext = ext.trim_start_matches('.');
                let content_type = match ext.to_lowercase().as_str() {
                    "png" => "image/png",
                    "jpg" | "jpeg" => "image/jpeg",
                    "gif" => "image/gif",
                    _ => "image/png",
                };
                let media_name = format!("image{}.{}", next_image_index, ext);
                let r_id = format!("rId{}", next_image_index);
                images.push((
                    media_name.clone(),
                    bytes.clone(),
                    content_type.to_string(),
                    r_id.clone(),
                ));

                // simple fixed size in EMUs (width x height). We'll use a default width and height.
                let cx = 5486400u64; // ~6 inches
                let cy = 3200400u64; // ~3.5 inches

                let drawing = format!(
                    "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\n  <wp:extent cx=\"{}\" cy=\"{}\"/>\n  <wp:docPr id=\"{}\" name=\"Picture {}\"/>\n  <a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\n    <a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\n      <pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\n        <pic:nvPicPr>\n          <pic:cNvPr id=\"0\" name=\"{}\"/>\n          <pic:cNvPicPr/>\n        </pic:nvPicPr>\n        <pic:blipFill>\n          <a:blip r:embed=\"{}\"/>\n          <a:stretch><a:fillRect/></a:stretch>\n        </pic:blipFill>\n        <pic:spPr>\n          <a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm>\n          <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>\n        </pic:spPr>\n      </pic:pic>\n    </a:graphicData>\n  </a:graphic>\n</wp:inline></w:drawing></w:r>",
                    cx, cy, next_image_index, next_image_index, media_name, r_id, cx, cy);

                runs_xml.push_str(&drawing);
                next_image_index += 1;
                continue;
            }

            let mut r_pr = String::new();
            if run.formatting.bold {
                r_pr.push_str("<w:b/>");
            }
            if run.formatting.italic {
                r_pr.push_str("<w:i/>");
            }
            if run.formatting.underline {
                r_pr.push_str("<w:u w:val=\"single\"/>");
            }
            if run.formatting.code {
                // set a monospace font for code runs (naive)
                r_pr.push_str("<w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\"/>");
            }
            if let Some(sz) = run.size {
                // w:sz expects half-points
                r_pr.push_str(&format!("<w:sz w:val=\"{}\"/>", sz));
            }

            let mut r_xml = String::new();
            r_xml.push_str("<w:r>");
            if !r_pr.is_empty() {
                r_xml.push_str(&format!("<w:rPr>{}</w:rPr>", r_pr));
            }
            let escaped = xml_escape(&run.text);
            r_xml.push_str(&format!("<w:t>{}</w:t>", escaped));
            r_xml.push_str("</w:r>");
            runs_xml.push_str(&r_xml);
        }

        let mut p_xml = String::new();
        p_xml.push_str("<w:p>");
        p_xml.push_str(&p_props);
        p_xml.push_str(&runs_xml);
        p_xml.push_str("</w:p>");
        body.push_str(&p_xml);
    }

    // minimal document.xml content with required namespaces for drawings and relationships
    let document_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
        <w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                    xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                    xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                    xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                    xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
            <w:body>{}<w:sectPr/></w:body>
        </w:document>"#,
        body
    );

    // Content Types and relationships required for a valid DOCX
    // Extend content types to include common image formats
    let content_types = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
    <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
    <Default Extension="xml" ContentType="application/xml"/>
    <Default Extension="png" ContentType="image/png"/>
    <Default Extension="jpg" ContentType="image/jpeg"/>
    <Default Extension="jpeg" ContentType="image/jpeg"/>
    <Default Extension="gif" ContentType="image/gif"/>
    <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
    <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
    <Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>
</Types>"#;

    let rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
    <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
    <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>"#;

    // Create zip (docx) package
    let file = std::fs::File::create(filename)?;
    let mut zip = zip::ZipWriter::new(file);
    use zip::write::FileOptions;

    let opts = FileOptions::default().compression_method(zip::CompressionMethod::Stored);

    zip.start_file("[Content_Types].xml", opts)?;
    zip.write_all(content_types.as_bytes())?;

    zip.add_directory("_rels/", opts)?;
    zip.start_file("_rels/.rels", opts)?;
    zip.write_all(rels.as_bytes())?;

    // Write document and media files
    zip.add_directory("word/", opts)?;
    // Add rels for document (images will be in word/_rels/document.xml.rels)
    zip.start_file("word/document.xml", opts)?;
    zip.write_all(document_xml.as_bytes())?;

    // If there are images, add media files and a document rels file
    if !images.is_empty() {
        zip.add_directory("word/media/", opts)?;
        // write each image
        for (media_name, bytes, _content_type, _r_id) in &images {
            let path = format!("word/media/{}", media_name);
            zip.start_file(path, opts)?;
            zip.write_all(bytes)?;
        }

        // Build document-level relationships for images
        let mut doc_rels = String::new();
        doc_rels.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        doc_rels.push_str("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n");
        // image rIds start at 1
        for (idx, (media_name, _bytes, _ctype, _r_id)) in images.iter().enumerate() {
            let rid = format!("rId{}", idx + 1);
            let target = format!("media/{}", media_name);
            doc_rels.push_str(&format!("  <Relationship Id=\"{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"{}\"/>\n", rid, target));
        }
        doc_rels.push_str("</Relationships>");

        zip.add_directory("word/_rels/", opts)?;
        zip.start_file("word/_rels/document.xml.rels", opts)?;
        zip.write_all(doc_rels.as_bytes())?;
    }

    // Add minimal docProps so Word is happier
    let core = r#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
    <dc:creator>url2doc</dc:creator>
    <cp:lastModifiedBy>url2doc</cp:lastModifiedBy>
    <dcterms:created xsi:type="dcterms:W3CDTF">2025-08-27T00:00:00Z</dcterms:created>
</cp:coreProperties>"#;

    let app = r#"<?xml version="1.0" encoding="UTF-8"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">
    <Application>url2doc</Application>
</Properties>"#;

    zip.add_directory("docProps/", opts)?;
    zip.start_file("docProps/core.xml", opts)?;
    zip.write_all(core.as_bytes())?;
    zip.start_file("docProps/app.xml", opts)?;
    zip.write_all(app.as_bytes())?;

    zip.finish()?;
    println!("[Info] 已生成最小化DOCX文件: {}", filename);
    Ok(())
}
