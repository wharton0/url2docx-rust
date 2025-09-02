use anyhow::{anyhow, Result};
use std::io::{self, Write};
use std::time::Duration;
use std::fs;

// 配置结构
#[derive(Debug, Clone)]
struct Config {
    chrome_binary_path: Option<String>,
    word_binary_path: Option<String>,
    timeout_seconds: u64,
}

impl Default for Config {
    fn default() -> Self {
        // Chrome路径配置 - 过滤空字符串
        let chrome_bin = std::env::var("CHROME_BINARY_PATH")
            .ok()
            .filter(|path| !path.trim().is_empty())
            .or_else(|| Some(r"C:\1.software\Thorium_AVX2_130.0.6723.174\BIN\thorium.exe".to_string()));
        
        // Word路径配置 - 过滤空字符串
        let word_bin = std::env::var("WORD_BINARY_PATH")
            .ok()
            .filter(|path| !path.trim().is_empty())
            .or_else(|| Some(r"C:\Program Files\Microsoft Office\root\Office16\WINWORD.EXE".to_string()));
        
        Self {
            chrome_binary_path: chrome_bin,
            word_binary_path: word_bin,
            timeout_seconds: 30,
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), anyhow::Error> {
    println!("{}", "=".repeat(50));
    println!("URL转Word工具 v5.0 - Wharton Wang @2025");
    println!("功能：获取网页内容 -> 生成HTML -> 用Word打开");
    println!("{}", "=".repeat(50));

    loop {
        print!("\n请输入网页 URL (输入 'q' 退出): ");
        io::stdout().flush().unwrap();

        let mut input = String::new();
        io::stdin().read_line(&mut input).unwrap();
        let input = input.trim();

        if input.to_lowercase() == "q" || input.to_lowercase() == "quit" || input.to_lowercase() == "exit" {
            break;
        }

        let url = if input.starts_with("http://") || input.starts_with("https://") {
            input.to_string()
        } else {
            format!("https://{}", input)
        };

        match process_url_ultra_simple(&url).await {
            Ok(filename) => {
                println!("处理完成！");
                println!("HTML文件已生成: {}", filename);
                println!("正在用Word打开文件...");
                
                // 直接用Word打开HTML文件
                let config = Config::default();
                if let Err(e) = open_with_word(&filename, &config) {
                    println!("自动打开失败: {}", e);
                    println!("请手动用Word打开 {} 文件", filename);
                }
            },
            Err(e) => println!("发生错误: {}", e),
        }
    }

    println!("\n程序退出。");
    Ok(())
}

async fn process_url_ultra_simple(url: &str) -> Result<String, anyhow::Error> {
    let config = Config::default();
    
    println!("[1/3] 正在获取网页内容...");
    
    // 获取网页的完整HTML内容
    let html_content = fetch_webpage_html(url, &config).await?;
    
    println!("[2/3] 正在清理和优化内容...");
    
    // 先提取标题
    use scraper::Html;
    let document = Html::parse_document(&html_content);
    let title = extract_title(&document);
    
    // 清理HTML内容，保留格式
    let cleaned_html = clean_html_for_word(&html_content, url);
    
    println!("[3/3] 正在保存HTML文件...");
    
    // 保存为HTML文件，使用标题命名
    let html_filename = save_html_file(&cleaned_html, &title)?;
    
    Ok(html_filename)
}

async fn fetch_webpage_html(url: &str, config: &Config) -> Result<String, anyhow::Error> {
    let url = url.to_string();
    let chrome_path = config.chrome_binary_path.clone();
    let timeout = config.timeout_seconds;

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

        // 等待页面完全加载
        std::thread::sleep(Duration::from_secs(3));

        // 获取页面的完整HTML
        let html = tab.get_content()?;
        
        Ok(html)
    });

    let html = join_handle.await.map_err(|e| anyhow!("浏览器任务失败: {}", e))??;
    Ok(html)
}

fn clean_html_for_word(html: &str, url: &str) -> String {
    use scraper::{Html, Selector};
    
    let document = Html::parse_document(html);
    
    // 尝试找到主要内容区域
    let content_selectors = [
        "article",
        "main", 
        "[role=\"main\"]",
        ".content",
        ".post-content", 
        ".entry-content",
        ".article-content",
        "#content",
        "body"
    ];
    
    let mut main_content = String::new();
    
    for selector_str in &content_selectors {
        if let Ok(selector) = Selector::parse(selector_str) {
            if let Some(element) = document.select(&selector).next() {
                let content = element.html();
                if content.len() > 500 { // 确保内容足够长
                    main_content = content;
                    break;
                }
            }
        }
    }
    
    if main_content.is_empty() {
        main_content = document.html();
    }
    
    // 创建一个完整的HTML文档，Word可以很好地处理
    let title = extract_title(&document);
    
    format!(r#"<!DOCTYPE html>
<html>
<head>
    <meta charset="UTF-8">
    <title>{}</title>
    <style>
        body {{
            font-family: "Microsoft YaHei", "Segoe UI", Arial, sans-serif;
            line-height: 1.6;
            max-width: 800px;
            margin: 0 auto;
            padding: 20px;
        }}
        h1, h2, h3, h4, h5, h6 {{
            color: #333;
            margin-top: 1.5em;
            margin-bottom: 0.5em;
        }}
        p {{
            margin-bottom: 1em;
        }}
        pre, code {{
            background-color: #f5f5f5;
            padding: 0.2em 0.4em;
            border-radius: 3px;
            font-family: "Consolas", "Monaco", monospace;
        }}
        pre {{
            padding: 1em;
            overflow-x: auto;
        }}
        blockquote {{
            border-left: 4px solid #ddd;
            margin: 1em 0;
            padding-left: 1em;
            color: #666;
        }}
        ul, ol {{
            margin-bottom: 1em;
        }}
        li {{
            margin-bottom: 0.5em;
        }}
        a {{
            color: #0066cc;
            text-decoration: none;
        }}
        a:hover {{
            text-decoration: underline;
        }}
        img {{
            max-width: 100%;
            height: auto;
        }}
        .source-url {{
            font-size: 0.9em;
            color: #666;
            margin-bottom: 2em;
            padding-bottom: 1em;
            border-bottom: 1px solid #ddd;
        }}
    </style>
</head>
<body>
    <div class="source-url">
        <p><a href="{}">{}</a></p>
    </div>
    {}
</body>
</html>"#, 
        title,
        url,
        url,
        main_content
    )
}

fn extract_title(document: &scraper::Html) -> String {
    use scraper::Selector;
    
    // 尝试从title标签获取标题
    if let Ok(selector) = Selector::parse("title") {
        if let Some(element) = document.select(&selector).next() {
            let title = element.text().collect::<String>().trim().to_string();
            if !title.is_empty() {
                return title;
            }
        }
    }
    
    // 尝试从h1标签获取标题
    if let Ok(selector) = Selector::parse("h1") {
        if let Some(element) = document.select(&selector).next() {
            let title = element.text().collect::<String>().trim().to_string();
            if !title.is_empty() {
                return title;
            }
        }
    }
    
    "网页内容".to_string()
}

fn save_html_file(html_content: &str, title: &str) -> Result<String, anyhow::Error> {
    use regex::Regex;
    
    // 使用标题作为文件名基础
    let mut base_name = title.to_string();
    
    // 如果标题为空或者是默认标题，使用备用名称
    if base_name.is_empty() || base_name == "网页内容" {
        base_name = "webpage".to_string();
    }
    
    // 限制文件名长度，避免过长
    if base_name.len() > 50 {
        base_name = base_name.chars().take(50).collect();
    }
    
    // 清理文件名，移除不允许的字符
    let re = Regex::new(r#"[\\/:*?"<>|]+"#).unwrap();
    let clean_name = re.replace_all(&base_name, "_");
    
    // 移除多余的空格和特殊字符
    let clean_name = clean_name.trim().replace(" ", "_");
    
    // 添加时间戳
    let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let filename = format!("{}_{}.html", clean_name, timestamp);
    
    // 保存文件
    fs::write(&filename, html_content)?;
    
    Ok(filename)
}

fn open_with_word(html_filename: &str, config: &Config) -> Result<(), anyhow::Error> {
    use std::process::Command;
    use std::path::Path;
    
    // 获取当前工作目录的绝对路径
    let current_dir = std::env::current_dir()?;
    let html_path = current_dir.join(html_filename);
    
    // 确保HTML文件存在
    if !html_path.exists() {
        return Err(anyhow!("HTML文件不存在: {}", html_path.display()));
    }
    
    // 使用配置中的Word路径
    if let Some(word_path) = &config.word_binary_path {
        if Path::new(word_path).exists() {
            println!("使用Word打开文件: {}", word_path);
            let output = Command::new(word_path)
                .arg(html_path.to_str().unwrap())
                .spawn();
            
            match output {
                Ok(_) => {
                    println!("已用Word打开HTML文件");
                    println!("在Word中按 Ctrl+S 保存，选择.docx格式即可");
                    Ok(())
                },
                Err(e) => {
                    Err(anyhow!("启动Word失败: {}", e))
                }
            }
        } else {
            Err(anyhow!("配置的Word路径不存在: {}", word_path))
        }
    } else {
        Err(anyhow!("未配置Word路径"))
    }
}