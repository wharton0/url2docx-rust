# URL转Word工具 (url2docx-rust)

一个用Rust编写的交互式网页内容提取工具，可以将网页转换为Word文档格式。

## 功能特点

- 🌐 **智能网页抓取**：使用无头浏览器获取完整的网页内容
- 📄 **HTML优化**：自动清理和优化HTML内容，适合Word导入
- 🎯 **智能内容提取**：自动识别主要内容区域
- ⚡ **快速转换**：直接生成HTML文件，用Word打开即可保存为DOCX
- 🔧 **灵活配置**：支持自定义Chrome和Word路径

## 安装要求

- Rust 1.70+
- Chrome/Chromium浏览器
- Microsoft Word

## 使用方法

1. **克隆项目**：
   ```bash
   git clone https://github.com/wharton0/url2docx-rust.git
   cd url2docx-rust
   ```

2. **编译运行**：
   ```bash
   cargo run
   ```

3. **输入网页URL**：
   ```
   请输入网页 URL (输入 'q' 退出): https://example.com
   ```

4. **自动处理**：
   - 程序会自动获取网页内容
   - 生成优化的HTML文件
   - 用Word打开HTML文件
   - 在Word中按 Ctrl+S 保存为DOCX格式

## 配置

### 环境变量

- `CHROME_BINARY_PATH`: 自定义Chrome浏览器路径
- `WORD_BINARY_PATH`: 自定义Word程序路径

### 默认路径

- Chrome: `C:\1.software\Thorium_AVX2_130.0.6723.174\BIN\thorium.exe`
- Word: `C:\Program Files\Microsoft Office\root\Office16\WINWORD.EXE`

## 工作流程

1. **网页抓取** - 使用无头Chrome获取完整页面内容
2. **内容清理** - 提取主要内容，移除广告和导航元素
3. **HTML优化** - 生成适合Word导入的HTML格式
4. **文件生成** - 保存为带时间戳的HTML文件
5. **Word打开** - 自动用Word打开HTML文件

## 技术栈

- **Rust** - 主要编程语言
- **headless_chrome** - 无头浏览器控制
- **scraper** - HTML解析和处理
- **tokio** - 异步运行时
- **anyhow** - 错误处理

## 许可证

MIT License

## 作者

whdqqq@hotmail.com

---

**注意**: 此工具专为Windows环境设计，需要安装Chrome和Word。