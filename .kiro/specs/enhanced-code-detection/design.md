# Design Document

## Overview

This design document outlines the architecture and implementation approach for enhancing code block detection in the web content extraction tool. The enhancement will replace the current basic tag-based detection with a multi-layered approach that combines HTML structure analysis, CSS class pattern matching, and content-based heuristics.

## Architecture

### High-Level Architecture

```
Web Content Input
       ↓
HTML Parsing (scraper crate)
       ↓
Element Processing Pipeline
       ↓
┌─────────────────────────────────┐
│     Code Detection Engine       │
│  ┌─────────────────────────────┐│
│  │   Tag-Based Detection       ││
│  └─────────────────────────────┘│
│  ┌─────────────────────────────┐│
│  │   CSS Class Detection       ││
│  └─────────────────────────────┘│
│  ┌─────────────────────────────┐│
│  │  Heuristic Detection        ││
│  └─────────────────────────────┘│
│  ┌─────────────────────────────┐│
│  │  Context Analysis           ││
│  └─────────────────────────────┘│
└─────────────────────────────────┘
       ↓
Word Document Generation
```

### Component Interaction Flow

1. **HTML Element Stream** → **Detection Engine** → **Classification Result**
2. **Classification Result** → **Context Validator** → **Final Decision**
3. **Final Decision** → **Formatting Engine** → **Word Document Output**

## Components and Interfaces

### 1. Code Detection Engine

**Purpose:** Central component that orchestrates the detection process using multiple strategies.

**Interface:**
```rust
pub struct CodeDetectionEngine {
    tag_detector: TagBasedDetector,
    class_detector: CssClassDetector,
    heuristic_detector: HeuristicDetector,
    context_analyzer: ContextAnalyzer,
}

impl CodeDetectionEngine {
    pub fn detect_code_block(&self, element: ElementRef) -> CodeBlockClassification;
    pub fn is_inline_code(&self, element: ElementRef) -> bool;
}

#[derive(Debug, Clone)]
pub enum CodeBlockClassification {
    Block(CodeBlockInfo),
    Inline,
    NotCode,
}

#[derive(Debug, Clone)]
pub struct CodeBlockInfo {
    pub confidence: f32,
    pub detected_language: Option<String>,
    pub detection_method: DetectionMethod,
}
```

### 2. Tag-Based Detector

**Purpose:** Handles traditional HTML tag-based detection (`<pre>`, `<code>`).

**Interface:**
```rust
pub struct TagBasedDetector;

impl TagBasedDetector {
    pub fn detect(&self, element: ElementRef) -> Option<CodeBlockInfo>;
    fn is_code_tag(&self, tag_name: &str) -> bool;
    fn is_pre_tag(&self, tag_name: &str) -> bool;
}
```

**Implementation Details:**
- Direct tag name matching for `pre` and `code` elements
- Highest confidence score (1.0) for `<pre>` tags
- Medium confidence (0.8) for standalone `<code>` tags
- Zero confidence for inline `<code>` elements

### 3. CSS Class Detector

**Purpose:** Identifies code blocks based on CSS class patterns used by syntax highlighting libraries.

**Interface:**
```rust
pub struct CssClassDetector {
    patterns: Vec<ClassPattern>,
}

#[derive(Debug)]
struct ClassPattern {
    pattern: String,
    confidence: f32,
    language_hint: Option<String>,
}

impl CssClassDetector {
    pub fn detect(&self, element: ElementRef) -> Option<CodeBlockInfo>;
    fn extract_language_from_class(&self, class: &str) -> Option<String>;
}
```

**Pattern Database:**
```rust
const CLASS_PATTERNS: &[(&str, f32, Option<&str>)] = &[
    ("highlight", 0.9, None),
    ("language-", 0.95, Some("extract")), // Extract language from class
    ("lang-", 0.95, Some("extract")),
    ("prettyprint", 0.85, None),
    ("hljs", 0.9, None),
    ("prism", 0.9, None),
    ("code-block", 0.8, None),
    ("sourceCode", 0.85, None),
    ("codehilite", 0.9, None),
    ("syntax", 0.7, None),
    ("terminal", 0.8, Some("bash")),
    ("console", 0.8, Some("bash")),
];
```

### 4. Heuristic Detector

**Purpose:** Analyzes text content to identify code-like patterns using statistical analysis.

**Interface:**
```rust
pub struct HeuristicDetector {
    code_patterns: Vec<CodePattern>,
    min_confidence_threshold: f32,
}

#[derive(Debug)]
struct CodePattern {
    pattern: Regex,
    weight: f32,
    category: PatternCategory,
}

#[derive(Debug)]
enum PatternCategory {
    Keyword,
    Syntax,
    Structure,
    Comment,
}

impl HeuristicDetector {
    pub fn detect(&self, element: ElementRef) -> Option<CodeBlockInfo>;
    fn analyze_content(&self, text: &str) -> ContentAnalysis;
    fn calculate_confidence(&self, analysis: &ContentAnalysis) -> f32;
}
```

**Pattern Definitions:**
```rust
const CODE_PATTERNS: &[(&str, f32, PatternCategory)] = &[
    // Keywords
    (r"\b(function|class|def|import|from|const|let|var)\b", 2.0, Keyword),
    (r"\b(public|private|static|return|if|for|while|try|catch)\b", 1.5, Keyword),
    
    // Syntax patterns
    (r"[{}()\[\];]", 1.0, Syntax),
    (r"=>|::|->|\|\|", 1.5, Syntax),
    
    // Comments
    (r"^\s*(//|#|/\*)", 2.0, Comment),
    
    // Structure
    (r"^\s{4,}|\t", 1.0, Structure), // Indentation
];
```

### 5. Context Analyzer

**Purpose:** Manages element relationships and prevents duplicate processing.

**Interface:**
```rust
pub struct ContextAnalyzer {
    processed_elements: HashSet<ElementId>,
}

impl ContextAnalyzer {
    pub fn is_inside_code_block(&self, element: ElementRef) -> bool;
    pub fn mark_processed(&mut self, element: ElementRef);
    pub fn should_skip(&self, element: ElementRef) -> bool;
    fn find_code_ancestor(&self, element: ElementRef) -> Option<ElementRef>;
}
```

### 6. Integration Layer

**Purpose:** Bridges the detection engine with the existing Word document generation system.

**Interface:**
```rust
pub struct CodeBlockFormatter {
    detection_engine: CodeDetectionEngine,
}

impl CodeBlockFormatter {
    pub fn process_element(&mut self, element: ElementRef, doc: &mut DocxDocument) -> ProcessResult;
    pub fn format_code_block(&self, info: &CodeBlockInfo, text: String) -> Paragraph;
    pub fn format_inline_code(&self, text: String) -> Run;
}

#[derive(Debug)]
pub enum ProcessResult {
    CodeBlockAdded,
    InlineCodeProcessed,
    SkippedNotCode,
    SkippedAlreadyProcessed,
}
```

## Data Models

### Core Data Structures

```rust
#[derive(Debug, Clone)]
pub struct DetectionResult {
    pub classification: CodeBlockClassification,
    pub confidence: f32,
    pub language: Option<String>,
    pub method: DetectionMethod,
    pub element_info: ElementInfo,
}

#[derive(Debug, Clone)]
pub enum DetectionMethod {
    TagBased,
    CssClass(String),
    Heuristic,
    Combined(Vec<DetectionMethod>),
}

#[derive(Debug, Clone)]
pub struct ElementInfo {
    pub tag_name: String,
    pub classes: Vec<String>,
    pub text_length: usize,
    pub line_count: usize,
}

#[derive(Debug)]
pub struct ContentAnalysis {
    pub total_lines: usize,
    pub non_empty_lines: usize,
    pub indented_lines: usize,
    pub keyword_matches: usize,
    pub syntax_matches: usize,
    pub comment_lines: usize,
    pub confidence_score: f32,
}
```

### Configuration Structure

```rust
#[derive(Debug, Clone)]
pub struct CodeDetectionConfig {
    pub heuristic_threshold: f32,
    pub min_content_length: usize,
    pub min_line_count: usize,
    pub inline_code_max_length: usize,
    pub enable_heuristic_detection: bool,
    pub enable_class_detection: bool,
    pub custom_patterns: Vec<CustomPattern>,
}

impl Default for CodeDetectionConfig {
    fn default() -> Self {
        Self {
            heuristic_threshold: 0.3,
            min_content_length: 10,
            min_line_count: 2,
            inline_code_max_length: 100,
            enable_heuristic_detection: true,
            enable_class_detection: true,
            custom_patterns: Vec::new(),
        }
    }
}
```

## Error Handling

### Error Types

```rust
#[derive(Debug, thiserror::Error)]
pub enum CodeDetectionError {
    #[error("Failed to parse CSS selector: {0}")]
    SelectorParseError(String),
    
    #[error("Element processing failed: {0}")]
    ElementProcessingError(String),
    
    #[error("Text extraction failed")]
    TextExtractionError,
    
    #[error("Invalid configuration: {0}")]
    ConfigurationError(String),
}

pub type DetectionResult<T> = Result<T, CodeDetectionError>;
```

### Error Recovery Strategy

1. **Graceful Degradation:** If advanced detection fails, fall back to basic tag detection
2. **Element Skipping:** Skip problematic elements rather than failing entire processing
3. **Logging:** Comprehensive logging for debugging without interrupting user workflow
4. **Configuration Validation:** Validate configuration at startup to prevent runtime errors

## Testing Strategy

### Unit Testing Approach

```rust
#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_tag_based_detection() {
        // Test traditional <pre><code> structures
    }
    
    #[test]
    fn test_css_class_detection() {
        // Test various syntax highlighting library patterns
    }
    
    #[test]
    fn test_heuristic_detection() {
        // Test content-based detection with various programming languages
    }
    
    #[test]
    fn test_inline_vs_block_distinction() {
        // Test proper classification of inline vs block code
    }
    
    #[test]
    fn test_context_awareness() {
        // Test ancestor checking and duplicate prevention
    }
}
```

### Integration Testing

1. **Real Website Testing:** Test against actual websites (GitHub, Stack Overflow, MDN)
2. **Performance Testing:** Measure processing time with large documents
3. **Memory Usage Testing:** Ensure no memory leaks with extensive processing
4. **Edge Case Testing:** Malformed HTML, nested structures, mixed content

### Test Data Management

```rust
pub struct TestCase {
    pub name: String,
    pub html: String,
    pub expected_classification: CodeBlockClassification,
    pub expected_language: Option<String>,
    pub description: String,
}

pub fn load_test_cases() -> Vec<TestCase> {
    // Load from external files or embedded data
}
```

## Performance Considerations

### Optimization Strategies

1. **Early Exit:** Stop processing when high-confidence detection is achieved
2. **Caching:** Cache compiled regex patterns and CSS selectors
3. **Lazy Evaluation:** Only perform expensive heuristic analysis when needed
4. **Memory Management:** Reuse detection objects across multiple elements

### Performance Metrics

- **Detection Time:** < 1ms per element for typical content
- **Memory Usage:** < 10MB additional memory for detection engine
- **Accuracy:** > 95% correct classification on test dataset
- **False Positive Rate:** < 5% for non-code content

### Scalability Design

```rust
pub struct DetectionMetrics {
    pub elements_processed: usize,
    pub code_blocks_found: usize,
    pub average_detection_time: Duration,
    pub memory_usage: usize,
}

impl CodeDetectionEngine {
    pub fn get_metrics(&self) -> DetectionMetrics;
    pub fn reset_metrics(&mut self);
}
```

## Security Considerations

### Input Validation

1. **HTML Sanitization:** Ensure malicious HTML doesn't cause issues
2. **Resource Limits:** Prevent excessive memory/CPU usage on large inputs
3. **Regex Safety:** Use safe regex patterns to prevent ReDoS attacks

### Privacy

1. **No External Requests:** All detection happens locally
2. **No Data Persistence:** Detection results are not stored permanently
3. **Content Isolation:** Each document processed independently

## Migration Strategy

### Backward Compatibility

1. **Gradual Rollout:** New detection can be enabled/disabled via configuration
2. **Fallback Mechanism:** Always fall back to existing detection if new system fails
3. **API Compatibility:** Maintain existing function signatures where possible

### Deployment Plan

1. **Phase 1:** Implement core detection engine with basic functionality
2. **Phase 2:** Add CSS class detection and heuristic analysis
3. **Phase 3:** Integrate with Word document generation
4. **Phase 4:** Performance optimization and comprehensive testing