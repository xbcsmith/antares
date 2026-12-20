// SPDX-FileCopyrightText: 2025 Brett Smith <xbcsmith@gmail.com>
// SPDX-License-Identifier: Apache-2.0

//! Validation Module
//!
//! This module provides structured types and utilities for campaign validation.
//! It defines categories for validation results, severity levels, and a unified
//! result type that enables consistent display in the validation panel.
//!
//! # Components
//!
//! - [`ValidationCategory`] - Categories for grouping validation results
//! - [`ValidationSeverity`] - Severity levels (Error, Warning, Info, Passed)
//! - [`ValidationResult`] - Structured validation result with category, severity, message

use std::fmt;
use std::path::PathBuf;

/// Categories for grouping validation results.
///
/// These categories correspond to the different data types and configuration
/// sections in a campaign, allowing validation results to be organized and
/// displayed in a logical manner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValidationCategory {
    /// Campaign metadata (id, name, author, version, etc.)
    Metadata,
    /// Campaign configuration (party size, starting level, etc.)
    Configuration,
    /// File paths and file system validation
    FilePaths,
    /// Item definitions and IDs
    Items,
    /// Spell definitions and IDs
    Spells,
    /// Monster definitions and IDs
    Monsters,
    /// Map definitions and IDs
    Maps,
    /// Condition definitions and IDs
    Conditions,
    /// Quest definitions and IDs
    Quests,
    /// Dialogue definitions and IDs
    Dialogues,
    /// NPC definitions and IDs
    NPCs,
    /// Class definitions
    Classes,
    /// Race definitions
    Races,
    /// Character definitions
    Characters,
    /// Proficiency definitions
    Proficiencies,
    /// Skill definitions
    Skills,
    /// Asset files (images, sounds, etc.)
    Assets,
    /// Balance analysis between party power and monster difficulty
    Balance,
    /// Economy analysis (gold and item distribution)
    Economy,
    /// Quest dependency validation (missing references, broken links)
    QuestDependencies,
    /// Content reachability analysis (unreferenced items/monsters)
    ContentReachability,
    /// Difficulty progression analysis (curve smoothness, level gaps)
    DifficultyProgression,
}

impl fmt::Display for ValidationCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display_name())
    }
}

impl ValidationCategory {
    /// Returns the display name for the category.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::validation::ValidationCategory;
    ///
    /// assert_eq!(ValidationCategory::Metadata.display_name(), "Metadata");
    /// assert_eq!(ValidationCategory::Items.display_name(), "Items");
    /// ```
    pub fn display_name(&self) -> &'static str {
        match self {
            ValidationCategory::Metadata => "Metadata",
            ValidationCategory::Configuration => "Configuration",
            ValidationCategory::FilePaths => "File Paths",
            ValidationCategory::Items => "Items",
            ValidationCategory::Spells => "Spells",
            ValidationCategory::Monsters => "Monsters",
            ValidationCategory::Maps => "Maps",
            ValidationCategory::Conditions => "Conditions",
            ValidationCategory::Quests => "Quests",
            ValidationCategory::Dialogues => "Dialogues",
            ValidationCategory::NPCs => "NPCs",
            ValidationCategory::Classes => "Classes",
            ValidationCategory::Races => "Races",
            ValidationCategory::Characters => "Characters",
            ValidationCategory::Proficiencies => "Proficiencies",
            ValidationCategory::Skills => "Skills",
            ValidationCategory::Assets => "Assets",
            ValidationCategory::Balance => "Balance",
            ValidationCategory::Economy => "Economy",
            ValidationCategory::QuestDependencies => "Quest Dependencies",
            ValidationCategory::ContentReachability => "Content Reachability",
            ValidationCategory::DifficultyProgression => "Difficulty Progression",
        }
    }

    /// Returns all validation categories in display order.
    ///
    /// Categories are ordered logically: metadata/config first, then data types,
    /// then assets.
    pub fn all() -> Vec<ValidationCategory> {
        vec![
            ValidationCategory::Metadata,
            ValidationCategory::Configuration,
            ValidationCategory::FilePaths,
            ValidationCategory::Items,
            ValidationCategory::Spells,
            ValidationCategory::Monsters,
            ValidationCategory::Maps,
            ValidationCategory::Conditions,
            ValidationCategory::Quests,
            ValidationCategory::Dialogues,
            ValidationCategory::NPCs,
            ValidationCategory::Classes,
            ValidationCategory::Races,
            ValidationCategory::Characters,
            ValidationCategory::Proficiencies,
            ValidationCategory::Skills,
            ValidationCategory::Assets,
            ValidationCategory::Balance,
            ValidationCategory::Economy,
            ValidationCategory::QuestDependencies,
            ValidationCategory::ContentReachability,
            ValidationCategory::DifficultyProgression,
        ]
    }

    /// Returns the icon for this category.
    pub fn icon(&self) -> &'static str {
        match self {
            ValidationCategory::Metadata => "📋",
            ValidationCategory::Configuration => "⚙️",
            ValidationCategory::FilePaths => "📁",
            ValidationCategory::Items => "🎒",
            ValidationCategory::Spells => "✨",
            ValidationCategory::Monsters => "👹",
            ValidationCategory::Maps => "🗺️",
            ValidationCategory::Conditions => "💀",
            ValidationCategory::Quests => "📜",
            ValidationCategory::Dialogues => "💬",
            ValidationCategory::NPCs => "🧙",
            ValidationCategory::Classes => "⚔️",
            ValidationCategory::Races => "👤",
            ValidationCategory::Characters => "🧑",
            ValidationCategory::Proficiencies => "📚",
            ValidationCategory::Skills => "🎯",
            ValidationCategory::Assets => "📦",
            ValidationCategory::Balance => "⚖️",
            ValidationCategory::Economy => "💰",
            ValidationCategory::QuestDependencies => "🔗",
            ValidationCategory::ContentReachability => "🔍",
            ValidationCategory::DifficultyProgression => "📈",
        }
    }
}

/// Severity level for validation results.
///
/// Severity determines how the result is displayed and whether it blocks
/// certain operations (e.g., test play requires no errors).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ValidationSeverity {
    /// Critical error that must be fixed immediately (most severe, numerically smallest)
    Critical,
    /// Error that must be fixed
    Error,
    /// Warning that should be addressed but doesn't block operations
    Warning,
    /// Informational message
    Info,
    /// Validation check passed successfully
    Passed,
}

impl ValidationSeverity {
    /// Returns the display icon for the severity.
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::validation::ValidationSeverity;
    ///
    /// assert_eq!(ValidationSeverity::Error.icon(), "❌");
    /// assert_eq!(ValidationSeverity::Warning.icon(), "⚠️");
    /// assert_eq!(ValidationSeverity::Passed.icon(), "✅");
    /// ```
    pub fn icon(&self) -> &'static str {
        match self {
            ValidationSeverity::Critical => "🔥",
            ValidationSeverity::Error => "❌",
            ValidationSeverity::Warning => "⚠️",
            ValidationSeverity::Info => "ℹ️",
            ValidationSeverity::Passed => "✅",
        }
    }

    /// Returns the color for displaying this severity.
    ///
    /// Returns an `egui::Color32` appropriate for the severity level.
    pub fn color(&self) -> eframe::egui::Color32 {
        match self {
            ValidationSeverity::Critical => eframe::egui::Color32::from_rgb(255, 50, 50),
            ValidationSeverity::Error => eframe::egui::Color32::from_rgb(255, 80, 80),
            ValidationSeverity::Warning => eframe::egui::Color32::from_rgb(255, 180, 0),
            ValidationSeverity::Info => eframe::egui::Color32::from_rgb(100, 180, 255),
            ValidationSeverity::Passed => eframe::egui::Color32::from_rgb(80, 200, 80),
        }
    }

    /// Returns the display name for the severity.
    pub fn display_name(&self) -> &'static str {
        match self {
            ValidationSeverity::Critical => "Critical",
            ValidationSeverity::Error => "Error",
            ValidationSeverity::Warning => "Warning",
            ValidationSeverity::Info => "Info",
            ValidationSeverity::Passed => "Passed",
        }
    }
}

/// A structured validation result.
///
/// This type captures all information needed to display a validation result
/// in the UI, including its category, severity, message, and optional file path.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationResult {
    /// The category this result belongs to
    pub category: ValidationCategory,
    /// The severity of the result
    pub severity: ValidationSeverity,
    /// The human-readable message
    pub message: String,
    /// Optional file path associated with the result
    pub file_path: Option<PathBuf>,
    /// Optional additional details about the issue
    pub details: Option<String>,
    /// Optional suggestion for how to fix the issue
    pub suggestion: Option<String>,
}

impl ValidationResult {
    /// Creates a new validation result.
    ///
    /// # Arguments
    ///
    /// * `category` - The category for grouping
    /// * `severity` - The severity level
    /// * `message` - Human-readable description
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::validation::{
    ///     ValidationCategory, ValidationSeverity, ValidationResult
    /// };
    ///
    /// let result = ValidationResult::new(
    ///     ValidationCategory::Metadata,
    ///     ValidationSeverity::Error,
    ///     "Campaign ID is required",
    /// );
    /// assert_eq!(result.severity, ValidationSeverity::Error);
    /// ```
    pub fn new(
        category: ValidationCategory,
        severity: ValidationSeverity,
        message: impl Into<String>,
    ) -> Self {
        Self {
            category,
            severity,
            message: message.into(),
            file_path: None,
            details: None,
            suggestion: None,
        }
    }

    /// Creates an error result.
    ///
    /// # Arguments
    ///
    /// * `category` - The category for grouping
    /// * `message` - Human-readable description
    pub fn error(category: ValidationCategory, message: impl Into<String>) -> Self {
        Self::new(category, ValidationSeverity::Error, message)
    }

    /// Creates a warning result.
    ///
    /// # Arguments
    ///
    /// * `category` - The category for grouping
    /// * `message` - Human-readable description
    pub fn warning(category: ValidationCategory, message: impl Into<String>) -> Self {
        Self::new(category, ValidationSeverity::Warning, message)
    }

    /// Creates an info result.
    ///
    /// # Arguments
    ///
    /// * `category` - The category for grouping
    /// * `message` - Human-readable description
    pub fn info(category: ValidationCategory, message: impl Into<String>) -> Self {
        Self::new(category, ValidationSeverity::Info, message)
    }

    /// Creates a passed result.
    ///
    /// # Arguments
    ///
    /// * `category` - The category for grouping
    /// * `message` - Human-readable description
    pub fn passed(category: ValidationCategory, message: impl Into<String>) -> Self {
        Self::new(category, ValidationSeverity::Passed, message)
    }

    /// Creates a critical result.
    ///
    /// # Arguments
    ///
    /// * `category` - The category for grouping
    /// * `message` - Human-readable description
    pub fn critical(category: ValidationCategory, message: impl Into<String>) -> Self {
        Self::new(category, ValidationSeverity::Critical, message)
    }

    /// Adds a file path to the result.
    ///
    /// # Arguments
    ///
    /// * `path` - The file path associated with this result
    pub fn with_file_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.file_path = Some(path.into());
        self
    }

    /// Adds additional details to the result.
    ///
    /// # Arguments
    ///
    /// * `details` - Additional context or detail about the issue
    pub fn with_details(mut self, details: impl Into<String>) -> Self {
        self.details = Some(details.into());
        self
    }

    /// Adds a suggestion for fixing the issue.
    ///
    /// # Arguments
    ///
    /// * `suggestion` - A suggestion for how to fix the issue
    pub fn with_suggestion(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = Some(suggestion.into());
        self
    }

    /// Returns true if this is an error.
    pub fn is_error(&self) -> bool {
        self.severity == ValidationSeverity::Error
    }

    /// Returns true if this is a warning.
    pub fn is_warning(&self) -> bool {
        self.severity == ValidationSeverity::Warning
    }

    /// Returns true if this is a passed check.
    pub fn is_passed(&self) -> bool {
        self.severity == ValidationSeverity::Passed
    }

    /// Returns true if this is a critical error.
    pub fn is_critical(&self) -> bool {
        self.severity == ValidationSeverity::Critical
    }
}

/// Summary statistics for validation results.
#[derive(Debug, Clone, Default)]
pub struct ValidationSummary {
    /// Number of critical errors (most severe)
    pub critical_count: usize,
    /// Number of errors
    pub error_count: usize,
    /// Number of warnings
    pub warning_count: usize,
    /// Number of info messages
    pub info_count: usize,
    /// Number of passed checks
    pub passed_count: usize,
}

impl ValidationSummary {
    /// Creates a summary from a list of validation results.
    ///
    /// # Arguments
    ///
    /// * `results` - Slice of validation results to summarize
    ///
    /// # Examples
    ///
    /// ```
    /// use campaign_builder::validation::{
    ///     ValidationCategory, ValidationResult, ValidationSummary
    /// };
    ///
    /// let results = vec![
    ///     ValidationResult::error(ValidationCategory::Metadata, "Error 1"),
    ///     ValidationResult::warning(ValidationCategory::Items, "Warning 1"),
    ///     ValidationResult::passed(ValidationCategory::Spells, "All spells valid"),
    /// ];
    ///
    /// let summary = ValidationSummary::from_results(&results);
    /// assert_eq!(summary.error_count, 1);
    /// assert_eq!(summary.warning_count, 1);
    /// assert_eq!(summary.passed_count, 1);
    /// ```
    pub fn from_results(results: &[ValidationResult]) -> Self {
        let mut summary = Self::default();
        for result in results {
            match result.severity {
                ValidationSeverity::Critical => summary.critical_count += 1,
                ValidationSeverity::Error => summary.error_count += 1,
                ValidationSeverity::Warning => summary.warning_count += 1,
                ValidationSeverity::Info => summary.info_count += 1,
                ValidationSeverity::Passed => summary.passed_count += 1,
            }
        }
        summary
    }

    /// Returns total number of results.
    pub fn total(&self) -> usize {
        self.critical_count
            + self.error_count
            + self.warning_count
            + self.info_count
            + self.passed_count
    }

    /// Returns true if there are no errors.
    pub fn has_no_errors(&self) -> bool {
        self.error_count == 0 && self.critical_count == 0
    }

    /// Returns true if all checks passed with no errors or warnings.
    pub fn all_passed(&self) -> bool {
        self.error_count == 0 && self.warning_count == 0
    }
}

/// Groups validation results by category.
///
/// # Arguments
///
/// * `results` - Slice of validation results to group
///
/// # Returns
///
/// A vector of tuples containing (category, results for that category),
/// ordered by category display order.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::{
///     ValidationCategory, ValidationResult, group_results_by_category
/// };
///
/// let results = vec![
///     ValidationResult::error(ValidationCategory::Items, "Item error"),
///     ValidationResult::error(ValidationCategory::Metadata, "Metadata error"),
///     ValidationResult::warning(ValidationCategory::Items, "Item warning"),
/// ];
///
/// let grouped = group_results_by_category(&results);
/// // Results are grouped by category in display order
/// ```
pub fn group_results_by_category(
    results: &[ValidationResult],
) -> Vec<(ValidationCategory, Vec<&ValidationResult>)> {
    let mut grouped: Vec<(ValidationCategory, Vec<&ValidationResult>)> = Vec::new();

    for category in ValidationCategory::all() {
        let category_results: Vec<&ValidationResult> =
            results.iter().filter(|r| r.category == category).collect();

        if !category_results.is_empty() {
            grouped.push((category, category_results));
        }
    }

    grouped
}

/// Counts results by category.
///
/// # Arguments
///
/// * `results` - Slice of validation results to count
/// * `category` - The category to count
///
/// # Returns
///
/// Number of results in the specified category.
pub fn count_by_category(results: &[ValidationResult], category: ValidationCategory) -> usize {
    results.iter().filter(|r| r.category == category).count()
}

/// Counts errors by category.
///
/// # Arguments
///
/// * `results` - Slice of validation results to count
/// * `category` - The category to count
///
/// # Returns
///
/// Number of errors in the specified category.
pub fn count_errors_by_category(
    results: &[ValidationResult],
    category: ValidationCategory,
) -> usize {
    results
        .iter()
        .filter(|r| r.category == category && r.is_error())
        .count()
}

/// Validates that a class_id reference exists in the available classes.
///
/// # Arguments
///
/// * `class_id` - The class ID to validate
/// * `available_classes` - Slice of valid class IDs
/// * `context` - Description of where the reference is used (e.g., "character 'Hero'")
///
/// # Returns
///
/// Returns `Some(ValidationResult)` with an error if the class_id is invalid,
/// or `None` if the reference is valid.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_class_id_reference;
///
/// let classes = vec!["knight".to_string(), "sorcerer".to_string()];
/// let result = validate_class_id_reference("knight", &classes, "character 'Hero'");
/// assert!(result.is_none()); // Valid reference
///
/// let result = validate_class_id_reference("invalid_class", &classes, "character 'Hero'");
/// assert!(result.is_some()); // Invalid reference
/// ```
pub fn validate_class_id_reference(
    class_id: &str,
    available_classes: &[String],
    context: &str,
) -> Option<ValidationResult> {
    if class_id.is_empty() {
        return Some(ValidationResult::error(
            ValidationCategory::Characters,
            format!("Empty class_id in {}", context),
        ));
    }

    if !available_classes.iter().any(|c| c == class_id) {
        Some(ValidationResult::error(
            ValidationCategory::Characters,
            format!(
                "Invalid class_id '{}' in {} (available: {})",
                class_id,
                context,
                if available_classes.is_empty() {
                    "none loaded".to_string()
                } else {
                    available_classes.join(", ")
                }
            ),
        ))
    } else {
        None
    }
}

/// Validates that a race_id reference exists in the available races.
///
/// # Arguments
///
/// * `race_id` - The race ID to validate
/// * `available_races` - Slice of valid race IDs
/// * `context` - Description of where the reference is used (e.g., "character 'Hero'")
///
/// # Returns
///
/// Returns `Some(ValidationResult)` with an error if the race_id is invalid,
/// or `None` if the reference is valid.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_race_id_reference;
///
/// let races = vec!["human".to_string(), "elf".to_string()];
/// let result = validate_race_id_reference("human", &races, "character 'Hero'");
/// assert!(result.is_none()); // Valid reference
///
/// let result = validate_race_id_reference("invalid_race", &races, "character 'Hero'");
/// assert!(result.is_some()); // Invalid reference
/// ```
pub fn validate_race_id_reference(
    race_id: &str,
    available_races: &[String],
    context: &str,
) -> Option<ValidationResult> {
    if race_id.is_empty() {
        return Some(ValidationResult::error(
            ValidationCategory::Characters,
            format!("Empty race_id in {}", context),
        ));
    }

    if !available_races.iter().any(|r| r == race_id) {
        Some(ValidationResult::error(
            ValidationCategory::Characters,
            format!(
                "Invalid race_id '{}' in {} (available: {})",
                race_id,
                context,
                if available_races.is_empty() {
                    "none loaded".to_string()
                } else {
                    available_races.join(", ")
                }
            ),
        ))
    } else {
        None
    }
}

/// Validates all class and race references in a collection of characters.
///
/// # Arguments
///
/// * `characters` - Iterator of (character_name, class_id, race_id) tuples
/// * `available_classes` - Slice of valid class IDs
/// * `available_races` - Slice of valid race IDs
///
/// # Returns
///
/// A vector of validation results for any invalid references found.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_character_references;
///
/// let characters = vec![
///     ("Hero".to_string(), "knight".to_string(), "human".to_string()),
///     ("Mage".to_string(), "sorcerer".to_string(), "elf".to_string()),
/// ];
/// let classes = vec!["knight".to_string(), "sorcerer".to_string()];
/// let races = vec!["human".to_string(), "elf".to_string()];
///
/// let results = validate_character_references(
///     characters.iter().map(|(n, c, r)| (n.as_str(), c.as_str(), r.as_str())),
///     &classes,
///     &races,
/// );
/// assert!(results.is_empty()); // All valid
/// ```
pub fn validate_character_references<'a>(
    characters: impl Iterator<Item = (&'a str, &'a str, &'a str)>,
    available_classes: &[String],
    available_races: &[String],
) -> Vec<ValidationResult> {
    let mut results = Vec::new();

    for (name, class_id, race_id) in characters {
        let context = format!("character '{}'", name);

        if let Some(result) = validate_class_id_reference(class_id, available_classes, &context) {
            results.push(result);
        }

        if let Some(result) = validate_race_id_reference(race_id, available_races, &context) {
            results.push(result);
        }
    }

    results
}

/// Standard proficiency IDs used in the game.
///
/// These are the proficiency IDs defined in data/proficiencies.ron.
pub const STANDARD_PROFICIENCY_IDS: &[&str] = &[
    "simple_weapon",
    "martial_melee",
    "martial_ranged",
    "blunt_weapon",
    "unarmed",
    "light_armor",
    "medium_armor",
    "heavy_armor",
    "shield",
    "arcane_item",
    "divine_item",
];

/// Validates that a proficiency ID is a known standard proficiency.
///
/// # Arguments
///
/// * `proficiency_id` - The proficiency ID to validate
/// * `context` - Description of where the reference is used (e.g., "class 'Knight'")
///
/// # Returns
///
/// Returns `Some(ValidationResult)` with a warning if the proficiency_id is not
/// a standard proficiency, or `None` if the reference is valid.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_proficiency_id;
///
/// let result = validate_proficiency_id("martial_melee", "class 'Knight'");
/// assert!(result.is_none()); // Valid proficiency
///
/// let result = validate_proficiency_id("unknown_prof", "class 'Knight'");
/// assert!(result.is_some()); // Unknown proficiency (warning)
/// ```
pub fn validate_proficiency_id(proficiency_id: &str, context: &str) -> Option<ValidationResult> {
    if proficiency_id.is_empty() {
        return Some(ValidationResult::warning(
            ValidationCategory::Classes,
            format!("Empty proficiency ID in {}", context),
        ));
    }

    if !STANDARD_PROFICIENCY_IDS.contains(&proficiency_id) {
        Some(ValidationResult::warning(
            ValidationCategory::Classes,
            format!(
                "Unknown proficiency ID '{}' in {} (standard: {})",
                proficiency_id,
                context,
                STANDARD_PROFICIENCY_IDS.join(", ")
            ),
        ))
    } else {
        None
    }
}

/// Validates all proficiency IDs in a class definition.
///
/// # Arguments
///
/// * `class_id` - The class identifier
/// * `proficiencies` - Iterator of proficiency IDs to validate
///
/// # Returns
///
/// A vector of validation results for any invalid proficiency IDs found.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_class_proficiencies;
///
/// let proficiencies = vec!["martial_melee", "heavy_armor", "shield"];
/// let results = validate_class_proficiencies("knight", proficiencies.into_iter());
/// assert!(results.is_empty()); // All valid
///
/// let proficiencies = vec!["martial_melee", "unknown_prof"];
/// let results = validate_class_proficiencies("knight", proficiencies.into_iter());
/// assert_eq!(results.len(), 1); // One warning for unknown_prof
/// ```
pub fn validate_class_proficiencies<'a>(
    class_id: &str,
    proficiencies: impl Iterator<Item = &'a str>,
) -> Vec<ValidationResult> {
    let mut results = Vec::new();
    let context = format!("class '{}'", class_id);

    for prof_id in proficiencies {
        if let Some(result) = validate_proficiency_id(prof_id, &context) {
            results.push(result);
        }
    }

    results
}

/// Validates all proficiency IDs in a race definition.
///
/// # Arguments
///
/// * `race_id` - The race identifier
/// * `proficiencies` - Iterator of proficiency IDs to validate
///
/// # Returns
///
/// A vector of validation results for any invalid proficiency IDs found.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_race_proficiencies;
///
/// let proficiencies = vec!["martial_ranged"];
/// let results = validate_race_proficiencies("elf", proficiencies.into_iter());
/// assert!(results.is_empty()); // All valid
/// ```
pub fn validate_race_proficiencies<'a>(
    race_id: &str,
    proficiencies: impl Iterator<Item = &'a str>,
) -> Vec<ValidationResult> {
    let mut results = Vec::new();
    let context = format!("race '{}'", race_id);

    for prof_id in proficiencies {
        if let Some(result) = validate_proficiency_id(prof_id, &context) {
            results.push(result);
        }
    }

    results
}

/// Standard item tags used in the game.
///
/// These are the conventional tags that races can mark as incompatible.
pub const STANDARD_ITEM_TAGS: &[&str] = &[
    "large_weapon",
    "two_handed",
    "heavy_armor",
    "elven_crafted",
    "dwarven_crafted",
    "requires_strength",
];

/// Validates that an item tag is a known standard tag.
///
/// # Arguments
///
/// * `tag` - The tag to validate
/// * `context` - Description of where the tag is used
///
/// # Returns
///
/// Returns `Some(ValidationResult)` with an info message if the tag is not
/// a standard tag, or `None` if the tag is recognized.
pub fn validate_item_tag(tag: &str, context: &str) -> Option<ValidationResult> {
    if tag.is_empty() {
        return Some(ValidationResult::warning(
            ValidationCategory::Items,
            format!("Empty tag in {}", context),
        ));
    }

    if !STANDARD_ITEM_TAGS.contains(&tag) {
        Some(ValidationResult::info(
            ValidationCategory::Items,
            format!(
                "Custom tag '{}' in {} (standard: {})",
                tag,
                context,
                STANDARD_ITEM_TAGS.join(", ")
            ),
        ))
    } else {
        None
    }
}

/// Validates all item tags for a race's incompatible_item_tags.
///
/// # Arguments
///
/// * `race_id` - The race identifier
/// * `tags` - Iterator of tag strings to validate
///
/// # Returns
///
/// A vector of validation results for any non-standard tags found.
pub fn validate_race_incompatible_tags<'a>(
    race_id: &str,
    tags: impl Iterator<Item = &'a str>,
) -> Vec<ValidationResult> {
    let mut results = Vec::new();
    let context = format!("race '{}' incompatible_item_tags", race_id);

    for tag in tags {
        if let Some(result) = validate_item_tag(tag, &context) {
            results.push(result);
        }
    }

    results
}

/// Validates all tags for an item.
///
/// # Arguments
///
/// * `item_id` - The item identifier
/// * `item_name` - The item name for display
/// * `tags` - Iterator of tag strings to validate
///
/// # Returns
///
/// A vector of validation results for any non-standard tags found.
pub fn validate_item_tags<'a>(
    item_id: u8,
    item_name: &str,
    tags: impl Iterator<Item = &'a str>,
) -> Vec<ValidationResult> {
    let mut results = Vec::new();
    let context = format!("item '{}' (ID: {})", item_name, item_id);

    for tag in tags {
        if let Some(result) = validate_item_tag(tag, &context) {
            results.push(result);
        }
    }

    results
}

/// Validates that a weapon has a classification set.
///
/// # Arguments
///
/// * `item_id` - The item identifier
/// * `item_name` - The item name for display
/// * `has_classification` - Whether the weapon has a non-default classification
///
/// # Returns
///
/// Returns a validation result if classification should be reviewed.
pub fn validate_weapon_classification(
    item_id: u8,
    item_name: &str,
    classification: &str,
) -> Option<ValidationResult> {
    // Simple is the default, so it's fine if set explicitly or by default
    // We just provide info that classification affects proficiency requirements
    Some(ValidationResult::info(
        ValidationCategory::Items,
        format!(
            "Weapon '{}' (ID: {}) classification: {} (requires {} proficiency)",
            item_name,
            item_id,
            classification,
            match classification {
                "Simple" => "simple_weapon",
                "MartialMelee" => "martial_melee",
                "MartialRanged" => "martial_ranged",
                "Blunt" => "blunt_weapon",
                "Unarmed" => "unarmed",
                _ => "unknown",
            }
        ),
    ))
}

/// Validates that an armor has a classification set.
///
/// # Arguments
///
/// * `item_id` - The item identifier
/// * `item_name` - The item name for display
/// * `classification` - The armor classification string
///
/// # Returns
///
/// Returns a validation result with info about the proficiency requirement.
pub fn validate_armor_classification(
    item_id: u8,
    item_name: &str,
    classification: &str,
) -> Option<ValidationResult> {
    Some(ValidationResult::info(
        ValidationCategory::Items,
        format!(
            "Armor '{}' (ID: {}) classification: {} (requires {} proficiency)",
            item_name,
            item_id,
            classification,
            match classification {
                "Light" => "light_armor",
                "Medium" => "medium_armor",
                "Heavy" => "heavy_armor",
                "Shield" => "shield",
                _ => "unknown",
            }
        ),
    ))
}

/// Errors returned by NPC reference validation helpers.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum NpcReferenceError {
    /// The NPC ID string is empty.
    #[error("NPC ID cannot be empty")]
    EmptyId,
    /// The NPC ID is not in the known-IDs set.
    #[error("NPC placement references unknown NPC ID: '{0}'")]
    UnknownNpcId(String),
    /// The dialogue ID is not in the known-IDs set.
    #[error("NPC references unknown dialogue ID: {0}")]
    UnknownDialogueId(u16),
    /// One of the quest IDs is not in the known-IDs set.
    #[error("NPC references unknown quest ID: {0}")]
    UnknownQuestId(u32),
}

#[cfg(test)]
/// Validates NPC placement references
///
/// Checks if NPC placement references a valid NPC ID from the NPC database.
///
/// # Arguments
///
/// * `npc_id` - The NPC ID from the placement
/// * `available_npc_ids` - Set of valid NPC IDs from the NPC database
///
/// # Returns
///
/// Returns `Ok(())` if valid, or an error message
pub fn validate_npc_placement_reference(
    npc_id: &str,
    available_npc_ids: &std::collections::HashSet<String>,
) -> Result<(), NpcReferenceError> {
    if npc_id.is_empty() {
        return Err(NpcReferenceError::EmptyId);
    }

    if !available_npc_ids.contains(npc_id) {
        return Err(NpcReferenceError::UnknownNpcId(npc_id.to_string()));
    }

    Ok(())
}

/// Validates NPC dialogue ID reference
///
/// Checks if NPC's dialogue_id references a valid dialogue from the dialogue database.
///
/// # Arguments
///
/// * `dialogue_id` - The dialogue ID from the NPC definition
/// * `available_dialogue_ids` - Set of valid dialogue IDs
///
/// # Returns
///
/// Returns `Ok(())` if valid, or an error message
pub fn validate_npc_dialogue_reference(
    dialogue_id: Option<u16>,
    available_dialogue_ids: &std::collections::HashSet<u16>,
) -> Result<(), NpcReferenceError> {
    if let Some(id) = dialogue_id
        && !available_dialogue_ids.contains(&id)
    {
        return Err(NpcReferenceError::UnknownDialogueId(id));
    }
    Ok(())
}

/// Validates NPC quest ID references
///
/// Checks if NPC's quest_ids reference valid quests from the quest database.
///
/// # Arguments
///
/// * `quest_ids` - The quest IDs from the NPC definition
/// * `available_quest_ids` - Set of valid quest IDs
///
/// # Returns
///
/// Returns `Ok(())` if all valid, or an error message with the first invalid ID
pub fn validate_npc_quest_references(
    quest_ids: &[u32],
    available_quest_ids: &std::collections::HashSet<u32>,
) -> Result<(), NpcReferenceError> {
    for quest_id in quest_ids {
        if !available_quest_ids.contains(quest_id) {
            return Err(NpcReferenceError::UnknownQuestId(*quest_id));
        }
    }
    Ok(())
}

/// Validates recruitable character events in maps
///
/// Checks that each RecruitableCharacter event references valid character and dialogue IDs.
///
/// # Arguments
///
/// * `maps` - All maps in the campaign
/// * `character_ids` - Set of valid character definition IDs
/// * `dialogue_ids` - Set of valid dialogue tree IDs
///
/// # Returns
///
/// Vector of validation results (errors for invalid references)
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_recruitable_character_references;
/// use std::collections::HashSet;
///
/// // Create test data
/// let char_ids: HashSet<String> = vec!["knight_01".to_string()].into_iter().collect();
/// let dialogue_ids: HashSet<u16> = vec![1000].into_iter().collect();
/// let maps = vec![]; // Would contain maps with recruitable events
///
/// let results = validate_recruitable_character_references(&maps, &char_ids, &dialogue_ids);
/// assert!(results.is_empty()); // No errors if all references valid
/// ```
pub fn validate_recruitable_character_references(
    maps: &[antares::domain::world::Map],
    character_ids: &std::collections::HashSet<String>,
    dialogue_ids: &std::collections::HashSet<u16>,
) -> Vec<ValidationResult> {
    let mut results = Vec::new();

    for map in maps {
        for event in map.events.values() {
            if let antares::domain::world::MapEvent::RecruitableCharacter {
                name,
                character_id,
                dialogue_id,
                ..
            } = event
            {
                // Validate character exists
                if !character_ids.contains(character_id) {
                    results.push(
                        ValidationResult::error(
                            ValidationCategory::Maps,
                            format!(
                                "Map {} [{}]: Recruitable character '{}' references invalid character ID '{}'",
                                map.id, name, name, character_id
                            ),
                        )
                        .with_file_path(format!("maps/map_{}.ron", map.id)),
                    );
                }

                // Validate dialogue if specified
                if let Some(dlg_id) = dialogue_id
                    && !dialogue_ids.contains(dlg_id)
                {
                    results.push(
                            ValidationResult::error(
                                ValidationCategory::Maps,
                                format!(
                                    "Map {} [{}]: Recruitable character '{}' references invalid dialogue ID {}",
                                    map.id, name, name, dlg_id
                                ),
                            )
                            .with_file_path(format!("maps/map_{}.ron", map.id)),
                        );
                }
            }
        }
    }

    results
}

// =============================================================================
// Spell Validation Functions
// =============================================================================

/// Validates spell data integrity: duplicate IDs and level range.
///
/// Checks that all spells have unique IDs and that their levels are within
/// the valid range of 1 through 7 (inclusive).
///
/// # Arguments
///
/// * `spells` - Slice of spell definitions to validate
///
/// # Returns
///
/// A vector of [`ValidationResult`] containing errors for each problem found,
/// or a single `Passed` result if all checks succeed.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_spell_data_integrity;
/// use antares::domain::magic::types::{Spell, SpellSchool, SpellContext, SpellTarget};
///
/// let spells = vec![
///     Spell::new(0x0101, "Heal", SpellSchool::Cleric, 1, 3, 0,
///         SpellContext::Anytime, SpellTarget::SingleCharacter, "Heals", None, 0, false),
/// ];
/// let results = validate_spell_data_integrity(&spells);
/// assert_eq!(results.len(), 1);
/// assert!(results[0].is_passed());
/// ```
pub fn validate_spell_data_integrity(
    spells: &[antares::domain::magic::types::Spell],
) -> Vec<ValidationResult> {
    let mut results = Vec::new();

    // Check for duplicate spell IDs
    let mut seen_ids = std::collections::HashSet::new();
    for spell in spells {
        if !seen_ids.insert(spell.id) {
            results.push(ValidationResult::error(
                ValidationCategory::Spells,
                format!(
                    "Duplicate spell ID {}: '{}' shares its ID with another spell",
                    spell.id, spell.name
                ),
            ));
        }
    }

    // Check that each spell's level is within the valid range 1..=7
    for spell in spells {
        if spell.level < 1 || spell.level > 7 {
            results.push(ValidationResult::error(
                ValidationCategory::Spells,
                format!(
                    "Spell '{}' (ID: {}) has level {} which is outside the valid range 1-7",
                    spell.name, spell.id, spell.level
                ),
            ));
        }
    }

    if results.is_empty() {
        results.push(ValidationResult::passed(
            ValidationCategory::Spells,
            "All spell data integrity checks passed".to_string(),
        ));
    }

    results
}

/// Validates that item `spell_effect` fields reference known spell IDs.
///
/// # Arguments
///
/// * `items`  - Slice of item definitions to validate
/// * `spells` - Slice of known spell definitions
///
/// # Returns
///
/// A vector of [`ValidationResult`] containing errors for each item whose
/// `spell_effect` ID does not match any entry in `spells`, or a single
/// `Passed` result when all references are valid.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_item_spell_effects;
/// use antares::domain::items::types::Item;
/// use antares::domain::magic::types::Spell;
///
/// let items: Vec<Item> = vec![];
/// let spells: Vec<Spell> = vec![];
/// let results = validate_item_spell_effects(&items, &spells);
/// assert_eq!(results.len(), 1);
/// assert!(results[0].is_passed());
/// ```
pub fn validate_item_spell_effects(
    items: &[antares::domain::items::types::Item],
    spells: &[antares::domain::magic::types::Spell],
) -> Vec<ValidationResult> {
    let mut results = Vec::new();
    let spell_ids: std::collections::HashSet<antares::domain::types::SpellId> =
        spells.iter().map(|s| s.id).collect();

    for item in items {
        if let Some(spell_id) = item.spell_effect
            && !spell_ids.contains(&spell_id)
        {
            results.push(ValidationResult::error(
                    ValidationCategory::Items,
                    format!(
                        "Item '{}' (ID: {}) has spell_effect ID {} which does not reference a known spell",
                        item.name, item.id, spell_id
                    ),
                ));
        }
    }

    if results.is_empty() {
        results.push(ValidationResult::passed(
            ValidationCategory::Items,
            "All item spell effect references are valid".to_string(),
        ));
    }

    results
}

/// Validates that consumable item spell effects reference known spell IDs.
///
/// Checks [`ConsumableEffect::CastSpell`] and [`ConsumableEffect::LearnSpell`]
/// variants to ensure the embedded spell ID exists in the known spell list.
///
/// # Arguments
///
/// * `items`  - Slice of item definitions to validate
/// * `spells` - Slice of known spell definitions
///
/// # Returns
///
/// A vector of [`ValidationResult`] with errors for each invalid reference,
/// or a single `Passed` result when all consumable spell effects are valid.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_consumable_spell_effects;
/// use antares::domain::items::types::Item;
/// use antares::domain::magic::types::Spell;
///
/// let items: Vec<Item> = vec![];
/// let spells: Vec<Spell> = vec![];
/// let results = validate_consumable_spell_effects(&items, &spells);
/// assert_eq!(results.len(), 1);
/// assert!(results[0].is_passed());
/// ```
pub fn validate_consumable_spell_effects(
    items: &[antares::domain::items::types::Item],
    spells: &[antares::domain::magic::types::Spell],
) -> Vec<ValidationResult> {
    use antares::domain::items::types::{ConsumableEffect, ItemType};

    let mut results = Vec::new();
    let spell_ids: std::collections::HashSet<antares::domain::types::SpellId> =
        spells.iter().map(|s| s.id).collect();

    for item in items {
        if let ItemType::Consumable(ref data) = item.item_type {
            let spell_id_opt = match &data.effect {
                ConsumableEffect::CastSpell(sid) => Some(*sid),
                ConsumableEffect::LearnSpell(sid) => Some(*sid),
                _ => None,
            };

            if let Some(spell_id) = spell_id_opt
                && !spell_ids.contains(&spell_id)
            {
                results.push(ValidationResult::error(
                        ValidationCategory::Items,
                        format!(
                            "Item '{}' (ID: {}) has consumable spell effect ID {} which does not reference a known spell",
                            item.name, item.id, spell_id
                        ),
                    ));
            }
        }
    }

    if results.is_empty() {
        results.push(ValidationResult::passed(
            ValidationCategory::Items,
            "All consumable spell effect references are valid".to_string(),
        ));
    }

    results
}

/// Validates that `LearnSpell` actions in dialogue trees reference known spell IDs.
///
/// Iterates every node (both node-level `actions` and per-choice `actions`) in
/// every [`DialogueTree`] and reports errors for any
/// [`DialogueAction::LearnSpell`] whose `spell_id` is not present in `spells`.
///
/// # Arguments
///
/// * `dialogues` - Slice of dialogue trees to validate
/// * `spells`    - Slice of known spell definitions
///
/// # Returns
///
/// A vector of [`ValidationResult`] with errors for each invalid reference,
/// or a single `Passed` result when all learn-spell actions are valid.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_dialogue_learn_spell_actions;
/// use antares::domain::dialogue::DialogueTree;
/// use antares::domain::magic::types::Spell;
///
/// let dialogues: Vec<DialogueTree> = vec![];
/// let spells: Vec<Spell> = vec![];
/// let results = validate_dialogue_learn_spell_actions(&dialogues, &spells);
/// assert_eq!(results.len(), 1);
/// assert!(results[0].is_passed());
/// ```
pub fn validate_dialogue_learn_spell_actions(
    dialogues: &[antares::domain::dialogue::DialogueTree],
    spells: &[antares::domain::magic::types::Spell],
) -> Vec<ValidationResult> {
    use antares::domain::dialogue::DialogueAction;

    let mut results = Vec::new();
    let spell_ids: std::collections::HashSet<antares::domain::types::SpellId> =
        spells.iter().map(|s| s.id).collect();

    for dialogue in dialogues {
        for (node_id, node) in &dialogue.nodes {
            // Check node-level actions
            for action in &node.actions {
                if let DialogueAction::LearnSpell { spell_id, .. } = action
                    && !spell_ids.contains(spell_id)
                {
                    results.push(ValidationResult::error(
                            ValidationCategory::Dialogues,
                            format!(
                                "Dialogue '{}' (ID: {}), node {}: LearnSpell action references unknown spell ID {}",
                                dialogue.name, dialogue.id, node_id, spell_id
                            ),
                        ));
                }
            }

            // Check actions attached to each choice
            for choice in &node.choices {
                for action in &choice.actions {
                    if let DialogueAction::LearnSpell { spell_id, .. } = action
                        && !spell_ids.contains(spell_id)
                    {
                        results.push(ValidationResult::error(
                                ValidationCategory::Dialogues,
                                format!(
                                    "Dialogue '{}' (ID: {}), node {}: choice LearnSpell action references unknown spell ID {}",
                                    dialogue.name, dialogue.id, node_id, spell_id
                                ),
                            ));
                    }
                }
            }
        }
    }

    if results.is_empty() {
        results.push(ValidationResult::passed(
            ValidationCategory::Dialogues,
            "All dialogue learn spell actions reference valid spells".to_string(),
        ));
    }

    results
}

/// Validates that `LearnSpell` quest rewards reference known spell IDs.
///
/// Iterates every reward in every [`Quest`] and reports errors for any
/// [`QuestReward::LearnSpell`] whose `spell_id` is not present in `spells`.
///
/// # Arguments
///
/// * `quests` - Slice of quest definitions to validate
/// * `spells` - Slice of known spell definitions
///
/// # Returns
///
/// A vector of [`ValidationResult`] with errors for each invalid reference,
/// or a single `Passed` result when all learn-spell rewards are valid.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_quest_learn_spell_rewards;
/// use antares::domain::quest::Quest;
/// use antares::domain::magic::types::Spell;
///
/// let quests: Vec<Quest> = vec![];
/// let spells: Vec<Spell> = vec![];
/// let results = validate_quest_learn_spell_rewards(&quests, &spells);
/// assert_eq!(results.len(), 1);
/// assert!(results[0].is_passed());
/// ```
pub fn validate_quest_learn_spell_rewards(
    quests: &[antares::domain::quest::Quest],
    spells: &[antares::domain::magic::types::Spell],
) -> Vec<ValidationResult> {
    use antares::domain::quest::QuestReward;

    let mut results = Vec::new();
    let spell_ids: std::collections::HashSet<antares::domain::types::SpellId> =
        spells.iter().map(|s| s.id).collect();

    for quest in quests {
        for reward in &quest.rewards {
            if let QuestReward::LearnSpell { spell_id } = reward
                && !spell_ids.contains(spell_id)
            {
                results.push(ValidationResult::error(
                    ValidationCategory::Quests,
                    format!(
                        "Quest '{}' (ID: {}) has LearnSpell reward with unknown spell ID {}",
                        quest.name, quest.id, spell_id
                    ),
                ));
            }
        }
    }

    if results.is_empty() {
        results.push(ValidationResult::passed(
            ValidationCategory::Quests,
            "All quest learn spell rewards reference valid spells".to_string(),
        ));
    }

    results
}

/// Validates that `starting_spells` in character definitions reference known spell IDs.
///
/// For each [`CharacterDefinition`] whose `starting_spells` list is non-empty,
/// every [`SpellId`] in that list is checked against the provided `spells` slice.
/// An error is produced for every spell ID that cannot be resolved, containing
/// the character's `id` and the unknown `spell_id` in the message to aid
/// campaign authors in locating the problem.
///
/// # Arguments
///
/// * `characters` - Slice of character definitions to validate
/// * `spells`     - Slice of known spell definitions (the campaign's spell database)
///
/// # Returns
///
/// A vector of [`ValidationResult`] with errors for each unresolvable spell
/// reference, or a single `Passed` result when all `starting_spells` are valid
/// (including the case where no characters carry any starting spells).
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_character_starting_spells;
/// use antares::domain::character_definition::CharacterDefinition;
/// use antares::domain::magic::types::Spell;
///
/// let characters: Vec<CharacterDefinition> = vec![];
/// let spells: Vec<Spell> = vec![];
/// let results = validate_character_starting_spells(&characters, &spells);
/// assert_eq!(results.len(), 1);
/// assert!(results[0].is_passed());
/// ```
pub fn validate_character_starting_spells(
    characters: &[antares::domain::character_definition::CharacterDefinition],
    spells: &[antares::domain::magic::types::Spell],
) -> Vec<ValidationResult> {
    let mut results = Vec::new();
    let spell_ids: std::collections::HashSet<antares::domain::types::SpellId> =
        spells.iter().map(|s| s.id).collect();

    for character in characters {
        for &spell_id in &character.starting_spells {
            if !spell_ids.contains(&spell_id) {
                results.push(ValidationResult::error(
                    ValidationCategory::Characters,
                    format!(
                        "Character '{}' (ID: {}) has starting_spells entry with unknown spell ID {}",
                        character.name, character.id, spell_id
                    ),
                ));
            }
        }
    }

    if results.is_empty() {
        results.push(ValidationResult::passed(
            ValidationCategory::Characters,
            "All character starting_spells references are valid".to_string(),
        ));
    }

    results
}

/// Validates NPC stock template references.
///
/// Checks that each NPC's `stock_template` field (when `Some`) references a
/// stock template that is present in the campaign's loaded template collection.
///
/// # Root Cause Note – False "Unknown Stock Template" Errors
///
/// `CampaignBuilderApp::validate_npc_ids()` reads template IDs from
/// `campaign_data.stock_templates`, a mirror that is only refreshed when the
/// user opens the Stock Templates tab.  If the user clicks *Validate Campaign*
/// before visiting that tab, the mirror may be empty even though the templates
/// are fully loaded in `stock_templates_editor_state`, causing every
/// stock-template reference to appear invalid.
///
/// The fix is applied in `validate_campaign()`: the mirror is synced from the
/// editor state before any validation pass runs.  This pure function always
/// operates on whatever slice is passed in, so callers must ensure they pass the
/// current (post-sync) snapshot rather than a stale cache.
///
/// # Arguments
///
/// * `npcs` - NPC definitions to validate
/// * `templates` - Known merchant stock templates in the campaign
///
/// # Returns
///
/// A vector of [`ValidationResult`] containing one [`ValidationResult::error`]
/// per NPC with an unresolvable `stock_template` reference, or a single
/// [`ValidationResult::passed`] when every reference resolves correctly.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_npc_stock_template_refs;
/// use antares::domain::world::NpcDefinition;
/// use antares::domain::world::npc_runtime::MerchantStockTemplate;
///
/// let mut npc = NpcDefinition::new("merchant_tom", "Tom", "tom.png");
/// npc.stock_template = Some("basic_goods".to_string());
///
/// let template = MerchantStockTemplate {
///     id: "basic_goods".to_string(),
///     entries: vec![],
///     magic_item_pool: vec![],
///     magic_slot_count: 0,
///     magic_refresh_days: 7,
///     description: String::new(),
/// };
///
/// let results = validate_npc_stock_template_refs(&[npc], &[template]);
/// assert_eq!(results.len(), 1);
/// assert!(results[0].is_passed());
/// ```
pub fn validate_npc_stock_template_refs(
    npcs: &[antares::domain::world::NpcDefinition],
    templates: &[antares::domain::world::npc_runtime::MerchantStockTemplate],
) -> Vec<ValidationResult> {
    let known_ids: std::collections::HashSet<&str> =
        templates.iter().map(|t| t.id.as_str()).collect();

    let mut results = Vec::new();

    for npc in npcs {
        if let Some(ref tmpl_id) = npc.stock_template
            && !known_ids.contains(tmpl_id.as_str())
        {
            results.push(ValidationResult::error(
                ValidationCategory::NPCs,
                format!(
                    "NPC '{}' references unknown stock template '{}'",
                    npc.id, tmpl_id
                ),
            ));
        }
    }

    if results.is_empty() {
        results.push(ValidationResult::passed(
            ValidationCategory::NPCs,
            "All NPC stock template references are valid".to_string(),
        ));
    }

    results
}

/// Validates NPC skill-trainer fields and `OpenSkillTraining` dialogue targets.
///
/// This pure validator is used by Campaign Builder validation so invalid skill
/// trainer data is caught even when the NPC editor screen was never opened.
///
/// # Arguments
///
/// * `npcs` - NPC definitions loaded for the campaign.
/// * `dialogues` - Dialogue trees loaded for the campaign.
/// * `skills` - Skill definitions loaded from `skills.ron`.
///
/// # Examples
///
/// ```
/// use campaign_builder::validation::validate_npc_skill_trainer_refs;
/// use antares::domain::skills::{SkillCategory, SkillDefinition, SkillScalingMode};
/// use antares::domain::world::NpcDefinition;
///
/// let skill = SkillDefinition {
///     id: "perception".to_string(),
///     name: "Perception".to_string(),
///     category: SkillCategory::Exploration,
///     description: "Notice hidden things.".to_string(),
///     scaling: SkillScalingMode::Flat,
///     max_rank: 10,
///     is_trainable: true,
/// };
///
/// let mut npc = NpcDefinition::new("sage", "Sage", "sage.png");
/// npc.is_skill_trainer = true;
/// npc.trainable_skill_ids = vec!["perception".to_string()];
///
/// let results = validate_npc_skill_trainer_refs(&[npc], &[], &[skill]);
/// assert!(results.iter().any(|r| r.is_error())); // missing dialogue path
/// ```
pub fn validate_npc_skill_trainer_refs(
    npcs: &[antares::domain::world::NpcDefinition],
    dialogues: &[antares::domain::dialogue::DialogueTree],
    skills: &[antares::domain::skills::SkillDefinition],
) -> Vec<ValidationResult> {
    use antares::domain::dialogue::DialogueAction;
    use std::collections::{HashMap, HashSet};

    let skill_by_id: HashMap<&str, &antares::domain::skills::SkillDefinition> = skills
        .iter()
        .map(|skill| (skill.id.as_str(), skill))
        .collect();
    let npc_by_id: HashMap<&str, &antares::domain::world::NpcDefinition> =
        npcs.iter().map(|npc| (npc.id.as_str(), npc)).collect();
    let dialogue_by_id: HashMap<
        antares::domain::dialogue::DialogueId,
        &antares::domain::dialogue::DialogueTree,
    > = dialogues
        .iter()
        .map(|dialogue| (dialogue.id, dialogue))
        .collect();

    let mut results = Vec::new();
    let mut seen_dialogue_targets = HashSet::new();

    for npc in npcs {
        if npc.is_skill_trainer {
            if npc.trainable_skill_ids.is_empty() {
                results.push(ValidationResult::error(
                    ValidationCategory::NPCs,
                    format!(
                        "Skill trainer NPC '{}' must offer at least one trainable skill",
                        npc.id
                    ),
                ));
            }

            for skill_id in &npc.trainable_skill_ids {
                match skill_by_id.get(skill_id.as_str()) {
                    Some(skill) if !skill.is_trainable => results.push(ValidationResult::error(
                        ValidationCategory::NPCs,
                        format!(
                            "Skill trainer NPC '{}' offers skill '{}' but that skill is not trainable",
                            npc.id, skill_id
                        ),
                    )),
                    Some(skill) => {
                        if let Some(max_rank) = npc.skill_training_max_rank
                            && max_rank > skill.max_rank {
                                results.push(ValidationResult::error(
                                    ValidationCategory::NPCs,
                                    format!(
                                        "Skill trainer NPC '{}' max rank {} exceeds skill '{}' max_rank {}",
                                        npc.id, max_rank, skill_id, skill.max_rank
                                    ),
                                ));
                            }
                    }
                    None => results.push(ValidationResult::error(
                        ValidationCategory::NPCs,
                        format!(
                            "Skill trainer NPC '{}' references unknown skill '{}'",
                            npc.id, skill_id
                        ),
                    )),
                }
            }

            if let Some(multiplier) = npc.skill_training_fee_multiplier
                && (!multiplier.is_finite() || multiplier <= 0.0)
            {
                results.push(ValidationResult::error(
                    ValidationCategory::NPCs,
                    format!(
                        "Skill trainer NPC '{}' has invalid skill training fee multiplier {}",
                        npc.id, multiplier
                    ),
                ));
            }

            match npc.dialogue_id.and_then(|dialogue_id| dialogue_by_id.get(&dialogue_id)) {
                Some(dialogue) if dialogue.contains_open_skill_training_for_npc(&npc.id) => {}
                Some(dialogue) => results.push(ValidationResult::error(
                    ValidationCategory::NPCs,
                    format!(
                        "Skill trainer NPC '{}' uses dialogue {} without an OpenSkillTraining path for itself",
                        npc.id, dialogue.id
                    ),
                )),
                None if npc.dialogue_id.is_some() => results.push(ValidationResult::error(
                    ValidationCategory::NPCs,
                    format!(
                        "Skill trainer NPC '{}' references missing dialogue {}",
                        npc.id,
                        npc.dialogue_id.unwrap_or_default()
                    ),
                )),
                None => results.push(ValidationResult::error(
                    ValidationCategory::NPCs,
                    format!("Skill trainer NPC '{}' has no dialogue assigned", npc.id),
                )),
            }
        } else if let Some(dialogue_id) = npc.dialogue_id
            && let Some(dialogue) = dialogue_by_id.get(&dialogue_id)
            && dialogue.has_sdk_managed_skill_trainer_content()
        {
            results.push(ValidationResult::error(
                        ValidationCategory::NPCs,
                        format!(
                            "Non-skill-trainer NPC '{}' still references dialogue {} with SDK-managed skill trainer content",
                            npc.id, dialogue.id
                        ),
                    ));
        }
    }

    for dialogue in dialogues {
        for (node_id, node) in &dialogue.nodes {
            for action in &node.actions {
                if let DialogueAction::OpenSkillTraining { npc_id } = action {
                    validate_open_skill_training_target(
                        &mut results,
                        &mut seen_dialogue_targets,
                        dialogue.id,
                        *node_id,
                        npc_id,
                        &npc_by_id,
                    );
                }
            }
            for choice in &node.choices {
                for action in &choice.actions {
                    if let DialogueAction::OpenSkillTraining { npc_id } = action {
                        validate_open_skill_training_target(
                            &mut results,
                            &mut seen_dialogue_targets,
                            dialogue.id,
                            *node_id,
                            npc_id,
                            &npc_by_id,
                        );
                    }
                }
            }
        }
    }

    if results.is_empty() {
        results.push(ValidationResult::passed(
            ValidationCategory::NPCs,
            "All NPC skill trainer references are valid".to_string(),
        ));
    }

    results
}

fn validate_open_skill_training_target(
    results: &mut Vec<ValidationResult>,
    seen_targets: &mut std::collections::HashSet<(
        antares::domain::dialogue::DialogueId,
        antares::domain::dialogue::NodeId,
        String,
    )>,
    dialogue_id: antares::domain::dialogue::DialogueId,
    node_id: antares::domain::dialogue::NodeId,
    npc_id: &str,
    npc_by_id: &std::collections::HashMap<&str, &antares::domain::world::NpcDefinition>,
) {
    let key = (dialogue_id, node_id, npc_id.to_string());
    if !seen_targets.insert(key) {
        return;
    }

    match npc_by_id.get(npc_id) {
        Some(npc) if npc.is_skill_trainer => {}
        Some(_) => results.push(ValidationResult::error(
            ValidationCategory::Dialogues,
            format!(
                "Dialogue {} node {} OpenSkillTraining references non-skill-trainer NPC '{}'",
                dialogue_id, node_id, npc_id
            ),
        )),
        None => results.push(ValidationResult::error(
            ValidationCategory::Dialogues,
            format!(
                "Dialogue {} node {} OpenSkillTraining references unknown NPC '{}'",
                dialogue_id, node_id, npc_id
            ),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_class_id_reference_valid() {
        let classes = vec!["knight".to_string(), "sorcerer".to_string()];
        let result = validate_class_id_reference("knight", &classes, "test character");
        assert!(result.is_none());
    }

    #[test]
    fn test_validate_class_id_reference_invalid() {
        let classes = vec!["knight".to_string(), "sorcerer".to_string()];
        let result = validate_class_id_reference("invalid", &classes, "test character");
        assert!(result.is_some());
        let result = result.unwrap();
        assert!(result.is_error());
        assert!(result.message.contains("invalid"));
    }

    #[test]
    fn test_validate_class_id_reference_empty() {
        let classes = vec!["knight".to_string()];
        let result = validate_class_id_reference("", &classes, "test character");
        assert!(result.is_some());
        assert!(result.unwrap().message.contains("Empty class_id"));
    }

    #[test]
    fn test_validate_race_id_reference_valid() {
        let races = vec!["human".to_string(), "elf".to_string()];
        let result = validate_race_id_reference("human", &races, "test character");
        assert!(result.is_none());
    }

    #[test]
    fn test_validate_race_id_reference_invalid() {
        let races = vec!["human".to_string(), "elf".to_string()];
        let result = validate_race_id_reference("invalid", &races, "test character");
        assert!(result.is_some());
        let result = result.unwrap();
        assert!(result.is_error());
        assert!(result.message.contains("invalid"));
    }

    #[test]
    fn test_validate_race_id_reference_empty() {
        let races = vec!["human".to_string()];
        let result = validate_race_id_reference("", &races, "test character");
        assert!(result.is_some());
        assert!(result.unwrap().message.contains("Empty race_id"));
    }

    #[test]
    fn test_validate_character_references_all_valid() {
        let characters = vec![("Hero", "knight", "human"), ("Mage", "sorcerer", "elf")];
        let classes = vec!["knight".to_string(), "sorcerer".to_string()];
        let races = vec!["human".to_string(), "elf".to_string()];

        let results = validate_character_references(characters.into_iter(), &classes, &races);
        assert!(results.is_empty());
    }

    #[test]
    fn test_validate_character_references_invalid_class() {
        let characters = vec![("Hero", "invalid_class", "human")];
        let classes = vec!["knight".to_string()];
        let races = vec!["human".to_string()];

        let results = validate_character_references(characters.into_iter(), &classes, &races);
        assert_eq!(results.len(), 1);
        assert!(results[0].is_error());
    }

    #[test]
    fn test_validate_character_references_invalid_race() {
        let characters = vec![("Hero", "knight", "invalid_race")];
        let classes = vec!["knight".to_string()];
        let races = vec!["human".to_string()];

        let results = validate_character_references(characters.into_iter(), &classes, &races);
        assert_eq!(results.len(), 1);
        assert!(results[0].is_error());
    }

    #[test]
    fn test_validate_character_references_both_invalid() {
        let characters = vec![("Hero", "invalid_class", "invalid_race")];
        let classes = vec!["knight".to_string()];
        let races = vec!["human".to_string()];

        let results = validate_character_references(characters.into_iter(), &classes, &races);
        assert_eq!(results.len(), 2);
    }

    // Proficiency validation tests

    #[test]
    fn test_validate_proficiency_id_valid() {
        let result = validate_proficiency_id("martial_melee", "class 'Knight'");
        assert!(result.is_none());
    }

    #[test]
    fn test_validate_proficiency_id_invalid() {
        let result = validate_proficiency_id("unknown_prof", "class 'Knight'");
        assert!(result.is_some());
        let result = result.unwrap();
        assert!(result.is_warning());
        assert!(result.message.contains("unknown_prof"));
    }

    #[test]
    fn test_validate_proficiency_id_empty() {
        let result = validate_proficiency_id("", "class 'Knight'");
        assert!(result.is_some());
        assert!(result.unwrap().message.contains("Empty proficiency ID"));
    }

    #[test]
    fn test_validate_class_proficiencies_all_valid() {
        let proficiencies = vec!["martial_melee", "heavy_armor", "shield"];
        let results = validate_class_proficiencies("knight", proficiencies.into_iter());
        assert!(results.is_empty());
    }

    #[test]
    fn test_validate_class_proficiencies_with_invalid() {
        let proficiencies = vec!["martial_melee", "unknown_prof", "heavy_armor"];
        let results = validate_class_proficiencies("knight", proficiencies.into_iter());
        assert_eq!(results.len(), 1);
        assert!(results[0].message.contains("unknown_prof"));
    }

    #[test]
    fn test_validate_race_proficiencies_valid() {
        let proficiencies = vec!["martial_ranged"];
        let results = validate_race_proficiencies("elf", proficiencies.into_iter());
        assert!(results.is_empty());
    }

    #[test]
    fn test_validate_race_proficiencies_with_invalid() {
        let proficiencies = vec!["bow_mastery"];
        let results = validate_race_proficiencies("elf", proficiencies.into_iter());
        assert_eq!(results.len(), 1);
        assert!(results[0].message.contains("bow_mastery"));
    }

    // Item tag validation tests

    #[test]
    fn test_validate_item_tag_valid() {
        let result = validate_item_tag("large_weapon", "item 'Greatsword'");
        assert!(result.is_none());
    }

    #[test]
    fn test_validate_item_tag_custom() {
        let result = validate_item_tag("custom_tag", "item 'Special Item'");
        assert!(result.is_some());
        // Custom tags are info, not warnings
        let result = result.unwrap();
        assert_eq!(result.severity, ValidationSeverity::Info);
    }

    #[test]
    fn test_validate_item_tag_empty() {
        let result = validate_item_tag("", "item 'Test'");
        assert!(result.is_some());
        assert!(result.unwrap().is_warning());
    }

    #[test]
    fn test_validate_race_incompatible_tags_valid() {
        let tags = vec!["large_weapon", "heavy_armor"];
        let results = validate_race_incompatible_tags("gnome", tags.into_iter());
        assert!(results.is_empty());
    }

    #[test]
    fn test_validate_race_incompatible_tags_custom() {
        let tags = vec!["large_weapon", "gnome_unfriendly"];
        let results = validate_race_incompatible_tags("gnome", tags.into_iter());
        assert_eq!(results.len(), 1);
        assert!(results[0].message.contains("gnome_unfriendly"));
    }

    #[test]
    fn test_validate_item_tags_valid() {
        let tags = vec!["two_handed", "large_weapon"];
        let results = validate_item_tags(1, "Greatsword", tags.into_iter());
        assert!(results.is_empty());
    }

    #[test]
    fn test_validate_item_tags_with_custom() {
        let tags = vec!["two_handed", "magical_aura"];
        let results = validate_item_tags(1, "Magic Sword", tags.into_iter());
        assert_eq!(results.len(), 1);
        assert!(results[0].message.contains("magical_aura"));
    }

    #[test]
    fn test_validate_weapon_classification() {
        let result = validate_weapon_classification(1, "Longsword", "MartialMelee");
        assert!(result.is_some());
        let result = result.unwrap();
        assert!(result.message.contains("martial_melee"));
    }

    #[test]
    fn test_validate_armor_classification() {
        let result = validate_armor_classification(10, "Plate Mail", "Heavy");
        assert!(result.is_some());
        let result = result.unwrap();
        assert!(result.message.contains("heavy_armor"));
    }

    #[test]
    fn test_standard_proficiency_ids_complete() {
        // Ensure all expected proficiencies are in the list
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"simple_weapon"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"martial_melee"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"martial_ranged"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"blunt_weapon"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"unarmed"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"light_armor"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"medium_armor"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"heavy_armor"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"shield"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"arcane_item"));
        assert!(STANDARD_PROFICIENCY_IDS.contains(&"divine_item"));
    }

    #[test]
    fn test_standard_item_tags_complete() {
        // Ensure all expected tags are in the list
        assert!(STANDARD_ITEM_TAGS.contains(&"large_weapon"));
        assert!(STANDARD_ITEM_TAGS.contains(&"two_handed"));
        assert!(STANDARD_ITEM_TAGS.contains(&"heavy_armor"));
        assert!(STANDARD_ITEM_TAGS.contains(&"elven_crafted"));
        assert!(STANDARD_ITEM_TAGS.contains(&"dwarven_crafted"));
        assert!(STANDARD_ITEM_TAGS.contains(&"requires_strength"));
    }

    #[test]
    fn test_validation_category_display_name() {
        assert_eq!(ValidationCategory::Metadata.display_name(), "Metadata");
        assert_eq!(ValidationCategory::Items.display_name(), "Items");
        assert_eq!(ValidationCategory::FilePaths.display_name(), "File Paths");
        assert_eq!(ValidationCategory::Balance.display_name(), "Balance");
        assert_eq!(ValidationCategory::Economy.display_name(), "Economy");
        assert_eq!(
            ValidationCategory::QuestDependencies.display_name(),
            "Quest Dependencies"
        );
        assert_eq!(
            ValidationCategory::ContentReachability.display_name(),
            "Content Reachability"
        );
        assert_eq!(
            ValidationCategory::DifficultyProgression.display_name(),
            "Difficulty Progression"
        );
    }

    #[test]
    fn test_validation_category_all() {
        let all = ValidationCategory::all();
        assert!(!all.is_empty());
        assert!(all.contains(&ValidationCategory::Metadata));
        assert!(all.contains(&ValidationCategory::Items));
        assert!(all.contains(&ValidationCategory::Assets));
        assert!(all.contains(&ValidationCategory::Balance));
        assert!(all.contains(&ValidationCategory::Economy));
        assert!(all.contains(&ValidationCategory::QuestDependencies));
        assert!(all.contains(&ValidationCategory::ContentReachability));
        assert!(all.contains(&ValidationCategory::DifficultyProgression));
    }

    #[test]
    fn test_validation_category_icon() {
        assert_eq!(ValidationCategory::Metadata.icon(), "📋");
        assert_eq!(ValidationCategory::Items.icon(), "🎒");
        assert_eq!(ValidationCategory::Spells.icon(), "✨");
    }

    #[test]
    fn test_validation_severity_icon() {
        assert_eq!(ValidationSeverity::Critical.icon(), "🔥");
        assert_eq!(ValidationSeverity::Error.icon(), "❌");
        assert_eq!(ValidationSeverity::Warning.icon(), "⚠️");
        assert_eq!(ValidationSeverity::Info.icon(), "ℹ️");
        assert_eq!(ValidationSeverity::Passed.icon(), "✅");
    }

    #[test]
    fn test_validation_severity_display_name() {
        assert_eq!(ValidationSeverity::Critical.display_name(), "Critical");
        assert_eq!(ValidationSeverity::Error.display_name(), "Error");
        assert_eq!(ValidationSeverity::Warning.display_name(), "Warning");
        assert_eq!(ValidationSeverity::Passed.display_name(), "Passed");
    }

    #[test]
    fn test_validation_severity_critical() {
        // Critical is most severe: numerically smallest (Critical < Error < Warning < Info < Passed)
        assert!(ValidationSeverity::Critical < ValidationSeverity::Error);
        assert!(ValidationSeverity::Error < ValidationSeverity::Warning);
        assert!(ValidationSeverity::Warning < ValidationSeverity::Info);
        assert!(ValidationSeverity::Info < ValidationSeverity::Passed);

        let result = ValidationResult::critical(ValidationCategory::Metadata, "Critical issue");
        assert!(result.is_critical());
        assert!(!result.is_error());
        assert_eq!(result.severity, ValidationSeverity::Critical);
        assert_eq!(result.severity.icon(), "🔥");
        assert_eq!(result.severity.display_name(), "Critical");
    }

    #[test]
    fn test_validation_result_new() {
        let result = ValidationResult::new(
            ValidationCategory::Metadata,
            ValidationSeverity::Error,
            "Test error message",
        );

        assert_eq!(result.category, ValidationCategory::Metadata);
        assert_eq!(result.severity, ValidationSeverity::Error);
        assert_eq!(result.message, "Test error message");
        assert!(result.file_path.is_none());
        assert!(result.details.is_none());
        assert!(result.suggestion.is_none());
    }

    #[test]
    fn test_validation_result_with_details_and_suggestion() {
        let result = ValidationResult::error(ValidationCategory::Items, "Item validation failed")
            .with_details("Item ID 42 is duplicated across two definitions")
            .with_suggestion("Assign a unique ID to each item");

        assert!(result.is_error());
        assert_eq!(
            result.details,
            Some("Item ID 42 is duplicated across two definitions".to_string())
        );
        assert_eq!(
            result.suggestion,
            Some("Assign a unique ID to each item".to_string())
        );
    }

    #[test]
    fn test_validation_result_error() {
        let result = ValidationResult::error(ValidationCategory::Items, "Duplicate item ID");

        assert_eq!(result.category, ValidationCategory::Items);
        assert!(result.is_error());
        assert!(!result.is_warning());
        assert!(!result.is_passed());
    }

    #[test]
    fn test_validation_result_warning() {
        let result = ValidationResult::warning(ValidationCategory::Metadata, "Author recommended");

        assert_eq!(result.category, ValidationCategory::Metadata);
        assert!(result.is_warning());
        assert!(!result.is_error());
    }

    #[test]
    fn test_validation_result_passed() {
        let result = ValidationResult::passed(ValidationCategory::Spells, "All spells valid");

        assert!(result.is_passed());
        assert!(!result.is_error());
        assert!(!result.is_warning());
    }

    #[test]
    fn test_validation_result_with_file_path() {
        let result = ValidationResult::error(ValidationCategory::FilePaths, "File not found")
            .with_file_path("data/items.ron");

        assert!(result.file_path.is_some());
        assert_eq!(result.file_path.unwrap(), PathBuf::from("data/items.ron"));
    }

    #[test]
    fn test_validation_summary_from_results() {
        let results = vec![
            ValidationResult::error(ValidationCategory::Metadata, "Error 1"),
            ValidationResult::error(ValidationCategory::Items, "Error 2"),
            ValidationResult::warning(ValidationCategory::Spells, "Warning 1"),
            ValidationResult::info(ValidationCategory::Configuration, "Info 1"),
            ValidationResult::passed(ValidationCategory::Monsters, "Passed 1"),
        ];

        let summary = ValidationSummary::from_results(&results);

        assert_eq!(summary.critical_count, 0);
        assert_eq!(summary.error_count, 2);
        assert_eq!(summary.warning_count, 1);
        assert_eq!(summary.info_count, 1);
        assert_eq!(summary.passed_count, 1);
        assert_eq!(summary.total(), 5);
    }

    #[test]
    fn test_validation_summary_critical_count() {
        let results = vec![
            ValidationResult::critical(ValidationCategory::Balance, "Critical balance issue"),
            ValidationResult::critical(ValidationCategory::Economy, "Critical economy issue"),
            ValidationResult::error(ValidationCategory::Metadata, "Regular error"),
            ValidationResult::warning(ValidationCategory::Items, "Warning"),
        ];

        let summary = ValidationSummary::from_results(&results);
        assert_eq!(summary.critical_count, 2);
        assert_eq!(summary.error_count, 1);
        assert_eq!(summary.total(), 4);

        // has_no_errors must also require no criticals
        assert!(!summary.has_no_errors());

        let no_error_results = vec![ValidationResult::warning(
            ValidationCategory::Metadata,
            "Just a warning",
        )];
        let clean_summary = ValidationSummary::from_results(&no_error_results);
        assert!(clean_summary.has_no_errors());
    }

    #[test]
    fn test_validation_summary_has_no_errors() {
        let results = vec![
            ValidationResult::warning(ValidationCategory::Metadata, "Warning"),
            ValidationResult::passed(ValidationCategory::Items, "Passed"),
        ];

        let summary = ValidationSummary::from_results(&results);
        assert!(summary.has_no_errors());
    }

    #[test]
    fn test_validation_summary_all_passed() {
        let results = vec![
            ValidationResult::passed(ValidationCategory::Metadata, "Passed 1"),
            ValidationResult::passed(ValidationCategory::Items, "Passed 2"),
        ];

        let summary = ValidationSummary::from_results(&results);
        assert!(summary.all_passed());

        // Add a warning - should not be "all passed"
        let results_with_warning = vec![
            ValidationResult::passed(ValidationCategory::Metadata, "Passed"),
            ValidationResult::warning(ValidationCategory::Items, "Warning"),
        ];

        let summary2 = ValidationSummary::from_results(&results_with_warning);
        assert!(!summary2.all_passed());
        assert!(summary2.has_no_errors());
    }

    #[test]
    fn test_group_results_by_category() {
        let results = vec![
            ValidationResult::error(ValidationCategory::Items, "Item error 1"),
            ValidationResult::error(ValidationCategory::Metadata, "Metadata error"),
            ValidationResult::warning(ValidationCategory::Items, "Item warning"),
            ValidationResult::passed(ValidationCategory::Spells, "Spells OK"),
        ];

        let grouped = group_results_by_category(&results);

        // Should have 3 categories with results
        assert_eq!(grouped.len(), 3);

        // Find metadata group
        let metadata_group = grouped
            .iter()
            .find(|(cat, _)| *cat == ValidationCategory::Metadata);
        assert!(metadata_group.is_some());
        assert_eq!(metadata_group.unwrap().1.len(), 1);

        // Find items group
        let items_group = grouped
            .iter()
            .find(|(cat, _)| *cat == ValidationCategory::Items);
        assert!(items_group.is_some());
        assert_eq!(items_group.unwrap().1.len(), 2);
    }

    #[test]
    fn test_count_by_category() {
        let results = vec![
            ValidationResult::error(ValidationCategory::Items, "Error 1"),
            ValidationResult::error(ValidationCategory::Items, "Error 2"),
            ValidationResult::warning(ValidationCategory::Items, "Warning"),
            ValidationResult::error(ValidationCategory::Metadata, "Metadata error"),
        ];

        assert_eq!(count_by_category(&results, ValidationCategory::Items), 3);
        assert_eq!(count_by_category(&results, ValidationCategory::Metadata), 1);
        assert_eq!(count_by_category(&results, ValidationCategory::Spells), 0);
    }

    #[test]
    fn test_count_errors_by_category() {
        let results = vec![
            ValidationResult::error(ValidationCategory::Items, "Error 1"),
            ValidationResult::error(ValidationCategory::Items, "Error 2"),
            ValidationResult::warning(ValidationCategory::Items, "Warning"),
            ValidationResult::error(ValidationCategory::Metadata, "Metadata error"),
        ];

        assert_eq!(
            count_errors_by_category(&results, ValidationCategory::Items),
            2
        );
        assert_eq!(
            count_errors_by_category(&results, ValidationCategory::Metadata),
            1
        );
    }

    #[test]
    fn test_validation_summary_empty() {
        let results: Vec<ValidationResult> = vec![];
        let summary = ValidationSummary::from_results(&results);
        assert_eq!(summary.error_count, 0);
        assert_eq!(summary.warning_count, 0);
        assert_eq!(summary.info_count, 0);
        assert_eq!(summary.passed_count, 0);
        assert_eq!(summary.total(), 0);
        assert!(summary.has_no_errors());
        assert!(summary.all_passed());
    }

    #[test]
    fn test_validate_npc_placement_reference_valid() {
        let mut available = std::collections::HashSet::new();
        available.insert("merchant_bob".to_string());
        available.insert("innkeeper_mary".to_string());

        assert!(validate_npc_placement_reference("merchant_bob", &available).is_ok());
    }

    #[test]
    fn test_validate_npc_placement_reference_invalid() {
        let mut available = std::collections::HashSet::new();
        available.insert("merchant_bob".to_string());

        let result = validate_npc_placement_reference("unknown_npc", &available);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("unknown NPC ID"));
    }

    #[test]
    fn test_validate_npc_placement_reference_empty() {
        let available = std::collections::HashSet::new();
        let result = validate_npc_placement_reference("", &available);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("cannot be empty"));
    }

    #[test]
    fn test_validate_npc_dialogue_reference_valid() {
        let mut available = std::collections::HashSet::new();
        available.insert(1);
        available.insert(5);

        assert!(validate_npc_dialogue_reference(Some(1), &available).is_ok());
        assert!(validate_npc_dialogue_reference(None, &available).is_ok());
    }

    #[test]
    fn test_validate_npc_dialogue_reference_invalid() {
        let mut available = std::collections::HashSet::new();
        available.insert(1);

        let result = validate_npc_dialogue_reference(Some(99), &available);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("unknown dialogue ID")
        );
    }

    #[test]
    fn test_validate_npc_quest_references_valid() {
        let mut available = std::collections::HashSet::new();
        available.insert(1);
        available.insert(2);
        available.insert(3);

        assert!(validate_npc_quest_references(&[1, 2], &available).is_ok());
        assert!(validate_npc_quest_references(&[], &available).is_ok());
    }

    #[test]
    fn test_validate_npc_quest_references_invalid() {
        let mut available = std::collections::HashSet::new();
        available.insert(1);
        available.insert(2);

        let result = validate_npc_quest_references(&[1, 99], &available);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("unknown quest ID: 99")
        );
    }

    #[test]
    fn test_validate_npc_quest_references_multiple_invalid() {
        let mut available = std::collections::HashSet::new();
        available.insert(1);

        // Should fail on first invalid quest
        let result = validate_npc_quest_references(&[99, 100], &available);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("unknown quest ID"));
    }

    #[test]
    fn test_validate_recruitable_character_valid_references() {
        use std::collections::HashSet;

        let char_ids: HashSet<String> = vec!["knight_01".to_string(), "wizard_02".to_string()]
            .into_iter()
            .collect();
        let dialogue_ids: HashSet<u16> = vec![1000, 1001].into_iter().collect();

        let mut map =
            antares::domain::world::Map::new(1, "Test Map".to_string(), "Test".to_string(), 10, 10);

        let pos = antares::domain::types::Position::new(5, 5);
        map.add_event(
            pos,
            antares::domain::world::MapEvent::RecruitableCharacter {
                name: "Knight".to_string(),
                description: "A knight".to_string(),
                character_id: "knight_01".to_string(),
                dialogue_id: Some(1000),
                time_condition: None,
                facing: None,
                face_on_dialogue: false,
            },
        );

        let results = validate_recruitable_character_references(&[map], &char_ids, &dialogue_ids);
        assert!(
            results.is_empty(),
            "Valid references should produce no errors"
        );
    }

    #[test]
    fn test_validate_recruitable_character_invalid_character_id() {
        use std::collections::HashSet;

        let char_ids: HashSet<String> = vec!["knight_01".to_string()].into_iter().collect();
        let dialogue_ids: HashSet<u16> = vec![1000].into_iter().collect();

        let mut map =
            antares::domain::world::Map::new(1, "Test Map".to_string(), "Test".to_string(), 10, 10);

        let pos = antares::domain::types::Position::new(5, 5);
        map.add_event(
            pos,
            antares::domain::world::MapEvent::RecruitableCharacter {
                name: "Unknown".to_string(),
                description: "Unknown".to_string(),
                character_id: "nonexistent_char".to_string(),
                dialogue_id: None,
                time_condition: None,
                facing: None,
                face_on_dialogue: false,
            },
        );

        let results = validate_recruitable_character_references(&[map], &char_ids, &dialogue_ids);
        assert!(
            !results.is_empty(),
            "Invalid character_id should produce error"
        );
        assert!(results[0].message.contains("invalid character ID"));
    }

    #[test]
    fn test_validate_recruitable_character_invalid_dialogue_id() {
        use std::collections::HashSet;

        let char_ids: HashSet<String> = vec!["knight_01".to_string()].into_iter().collect();
        let dialogue_ids: HashSet<u16> = vec![1000].into_iter().collect();

        let mut map =
            antares::domain::world::Map::new(1, "Test Map".to_string(), "Test".to_string(), 10, 10);

        let pos = antares::domain::types::Position::new(5, 5);
        map.add_event(
            pos,
            antares::domain::world::MapEvent::RecruitableCharacter {
                name: "Knight".to_string(),
                description: "A knight".to_string(),
                character_id: "knight_01".to_string(),
                dialogue_id: Some(9999), // Invalid
                time_condition: None,
                facing: None,
                face_on_dialogue: false,
            },
        );

        let results = validate_recruitable_character_references(&[map], &char_ids, &dialogue_ids);
        assert!(
            !results.is_empty(),
            "Invalid dialogue_id should produce error"
        );
        assert!(results[0].message.contains("invalid dialogue ID"));
    }

    // =========================================================================
    // Spell Validation Function Tests
    // =========================================================================

    fn make_spell(
        id: antares::domain::types::SpellId,
        level: u8,
    ) -> antares::domain::magic::types::Spell {
        antares::domain::magic::types::Spell::new(
            id,
            format!("Spell {:#06x}", id),
            antares::domain::magic::types::SpellSchool::Cleric,
            level,
            3,
            0,
            antares::domain::magic::types::SpellContext::Anytime,
            antares::domain::magic::types::SpellTarget::SingleCharacter,
            "Test spell description",
            None,
            0,
            false,
        )
    }

    fn make_weapon_item(
        id: antares::domain::types::ItemId,
        spell_effect: Option<antares::domain::types::SpellId>,
    ) -> antares::domain::items::types::Item {
        use antares::domain::items::types::{ItemType, WeaponClassification, WeaponData};
        use antares::domain::types::DiceRoll;
        antares::domain::items::types::Item {
            id,
            name: format!("Item {}", id),
            item_type: ItemType::Weapon(WeaponData {
                damage: DiceRoll::new(1, 6, 0),
                bonus: 0,
                hands_required: 1,
                classification: WeaponClassification::Simple,
            }),
            base_cost: 10,
            sell_cost: 5,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect,
            max_charges: 0,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        }
    }

    fn make_consumable_item(
        id: antares::domain::types::ItemId,
        effect: antares::domain::items::types::ConsumableEffect,
    ) -> antares::domain::items::types::Item {
        use antares::domain::items::types::{ConsumableData, ItemType};
        antares::domain::items::types::Item {
            id,
            name: format!("Consumable {}", id),
            item_type: ItemType::Consumable(ConsumableData {
                effect,
                is_combat_usable: true,
                duration_minutes: None,
            }),
            base_cost: 10,
            sell_cost: 5,
            alignment_restriction: None,
            constant_bonus: None,
            temporary_bonus: None,
            spell_effect: None,
            max_charges: 1,
            is_cursed: false,
            icon_path: None,
            tags: vec![],
            mesh_descriptor_override: None,
            mesh_id: None,
        }
    }

    // --- validate_spell_data_integrity ---

    #[test]
    fn test_validate_spell_data_integrity_valid_spells_returns_passed() {
        let spells = vec![
            make_spell(0x0101, 1),
            make_spell(0x0102, 3),
            make_spell(0x0201, 7),
        ];
        let results = validate_spell_data_integrity(&spells);
        assert_eq!(
            results.len(),
            1,
            "Only a Passed result expected for valid spells"
        );
        assert!(
            results[0].is_passed(),
            "All valid spells should yield a Passed result"
        );
    }

    #[test]
    fn test_validate_spell_data_integrity_duplicate_ids_returns_error() {
        let spells = vec![make_spell(0x0101, 1), make_spell(0x0101, 2)];
        let results = validate_spell_data_integrity(&spells);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Duplicate ID should produce an error"
        );
        assert!(
            results
                .iter()
                .any(|r| r.message.contains("Duplicate spell ID")),
            "Error message should mention duplicate spell ID"
        );
    }

    #[test]
    fn test_validate_spell_data_integrity_level_out_of_range_returns_error() {
        let mut spell = make_spell(0x0101, 1);
        spell.level = 8;
        let results = validate_spell_data_integrity(&[spell]);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Level 8 should produce an error"
        );
        assert!(
            results
                .iter()
                .any(|r| r.message.contains("outside the valid range")),
            "Error message should mention invalid range"
        );
    }

    #[test]
    fn test_validate_spell_data_integrity_level_zero_returns_error() {
        let mut spell = make_spell(0x0101, 1);
        spell.level = 0;
        let results = validate_spell_data_integrity(&[spell]);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Level 0 should produce an error"
        );
    }

    #[test]
    fn test_validate_spell_data_integrity_empty_spells_returns_passed() {
        let results = validate_spell_data_integrity(&[]);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Empty spell list should yield a Passed result"
        );
    }

    // --- validate_item_spell_effects ---

    #[test]
    fn test_validate_item_spell_effects_no_spell_effect_returns_passed() {
        let items = vec![make_weapon_item(1, None), make_weapon_item(2, None)];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_item_spell_effects(&items, &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Items without spell_effect should yield Passed"
        );
    }

    #[test]
    fn test_validate_item_spell_effects_valid_spell_id_returns_passed() {
        let items = vec![make_weapon_item(1, Some(0x0101))];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_item_spell_effects(&items, &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Valid spell_effect ID should yield Passed"
        );
    }

    #[test]
    fn test_validate_item_spell_effects_invalid_spell_id_returns_error() {
        let items = vec![make_weapon_item(1, Some(0x9999))];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_item_spell_effects(&items, &spells);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Unknown spell_effect ID should produce error"
        );
        assert!(
            results
                .iter()
                .any(|r| r.message.contains("does not reference a known spell")),
            "Error message should describe the issue"
        );
    }

    #[test]
    fn test_validate_item_spell_effects_empty_inputs_returns_passed() {
        let results = validate_item_spell_effects(&[], &[]);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Empty item/spell lists should yield Passed"
        );
    }

    // --- validate_consumable_spell_effects ---

    #[test]
    fn test_validate_consumable_spell_effects_non_spell_consumable_returns_passed() {
        use antares::domain::items::types::ConsumableEffect;
        let items = vec![make_consumable_item(1, ConsumableEffect::HealHp(10))];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_consumable_spell_effects(&items, &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Non-spell consumable should yield Passed"
        );
    }

    #[test]
    fn test_validate_consumable_spell_effects_valid_cast_spell_returns_passed() {
        use antares::domain::items::types::ConsumableEffect;
        let items = vec![make_consumable_item(1, ConsumableEffect::CastSpell(0x0101))];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_consumable_spell_effects(&items, &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Valid CastSpell ID should yield Passed"
        );
    }

    #[test]
    fn test_validate_consumable_spell_effects_invalid_learn_spell_returns_error() {
        use antares::domain::items::types::ConsumableEffect;
        let items = vec![make_consumable_item(
            1,
            ConsumableEffect::LearnSpell(0x9999),
        )];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_consumable_spell_effects(&items, &spells);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Unknown LearnSpell ID should produce error"
        );
        assert!(
            results
                .iter()
                .any(|r| r.message.contains("does not reference a known spell")),
            "Error message should describe the issue"
        );
    }

    #[test]
    fn test_validate_consumable_spell_effects_invalid_cast_spell_returns_error() {
        use antares::domain::items::types::ConsumableEffect;
        let items = vec![make_consumable_item(2, ConsumableEffect::CastSpell(0x8888))];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_consumable_spell_effects(&items, &spells);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Unknown CastSpell ID should produce error"
        );
    }

    #[test]
    fn test_validate_consumable_spell_effects_empty_inputs_returns_passed() {
        let results = validate_consumable_spell_effects(&[], &[]);
        assert_eq!(results.len(), 1);
        assert!(results[0].is_passed(), "Empty inputs should yield Passed");
    }

    // --- validate_dialogue_learn_spell_actions ---

    #[test]
    fn test_validate_dialogue_learn_spell_actions_empty_dialogues_returns_passed() {
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_dialogue_learn_spell_actions(&[], &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Empty dialogue list should yield Passed"
        );
    }

    #[test]
    fn test_validate_dialogue_learn_spell_actions_valid_spell_id_returns_passed() {
        use antares::domain::dialogue::{DialogueAction, DialogueNode, DialogueTree};
        let spells = vec![make_spell(0x0101, 1)];

        let mut tree = DialogueTree::new(1, "Test Dialogue", 1);
        let mut node = DialogueNode::new(1, "Greetings, traveller!");
        node.add_action(DialogueAction::LearnSpell {
            spell_id: 0x0101,
            target_character_id: None,
        });
        tree.add_node(node);

        let results = validate_dialogue_learn_spell_actions(&[tree], &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Valid LearnSpell action should yield Passed"
        );
    }

    #[test]
    fn test_validate_dialogue_learn_spell_actions_invalid_spell_id_returns_error() {
        use antares::domain::dialogue::{DialogueAction, DialogueNode, DialogueTree};
        let spells = vec![make_spell(0x0101, 1)];

        let mut tree = DialogueTree::new(2, "Sage Dialogue", 1);
        let mut node = DialogueNode::new(1, "Learn this forbidden spell!");
        node.add_action(DialogueAction::LearnSpell {
            spell_id: 0x9999,
            target_character_id: None,
        });
        tree.add_node(node);

        let results = validate_dialogue_learn_spell_actions(&[tree], &spells);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Unknown spell_id in LearnSpell action should produce error"
        );
        assert!(
            results
                .iter()
                .any(|r| r.message.contains("unknown spell ID")),
            "Error message should mention unknown spell ID"
        );
    }

    #[test]
    fn test_validate_dialogue_learn_spell_actions_choice_invalid_spell_id_returns_error() {
        use antares::domain::dialogue::{
            DialogueAction, DialogueChoice, DialogueNode, DialogueTree,
        };
        let spells = vec![make_spell(0x0101, 1)];

        let mut tree = DialogueTree::new(3, "Choice Dialogue", 1);
        let mut node = DialogueNode::new(1, "Pick wisely.");
        let mut choice = DialogueChoice::new("Teach me the spell", None);
        choice.actions.push(DialogueAction::LearnSpell {
            spell_id: 0x7777,
            target_character_id: None,
        });
        node.add_choice(choice);
        tree.add_node(node);

        let results = validate_dialogue_learn_spell_actions(&[tree], &spells);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Unknown spell_id in choice action should produce error"
        );
    }

    // --- validate_quest_learn_spell_rewards ---

    #[test]
    fn test_validate_quest_learn_spell_rewards_no_learn_spell_rewards_returns_passed() {
        use antares::domain::quest::{Quest, QuestReward};
        let spells = vec![make_spell(0x0101, 1)];
        let mut quest = Quest::new(1, "The Goblin King", "Slay the goblin king");
        quest.rewards.push(QuestReward::Experience(500));
        quest.rewards.push(QuestReward::Gold(100));

        let results = validate_quest_learn_spell_rewards(&[quest], &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Quest with no LearnSpell rewards should yield Passed"
        );
    }

    #[test]
    fn test_validate_quest_learn_spell_rewards_valid_spell_id_returns_passed() {
        use antares::domain::quest::{Quest, QuestReward};
        let spells = vec![make_spell(0x0101, 1)];
        let mut quest = Quest::new(2, "Arcane Discovery", "Find the hidden tome");
        quest
            .rewards
            .push(QuestReward::LearnSpell { spell_id: 0x0101 });

        let results = validate_quest_learn_spell_rewards(&[quest], &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Valid LearnSpell reward should yield Passed"
        );
    }

    #[test]
    fn test_validate_quest_learn_spell_rewards_invalid_spell_id_returns_error() {
        use antares::domain::quest::{Quest, QuestReward};
        let spells = vec![make_spell(0x0101, 1)];
        let mut quest = Quest::new(3, "Mystery Quest", "A strange quest");
        quest
            .rewards
            .push(QuestReward::LearnSpell { spell_id: 0x9999 });

        let results = validate_quest_learn_spell_rewards(&[quest], &spells);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Unknown spell ID in LearnSpell reward should produce error"
        );
        assert!(
            results
                .iter()
                .any(|r| r.message.contains("unknown spell ID")),
            "Error message should mention unknown spell ID"
        );
    }

    #[test]
    fn test_validate_quest_learn_spell_rewards_empty_inputs_returns_passed() {
        let results = validate_quest_learn_spell_rewards(&[], &[]);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Empty quest/spell lists should yield Passed"
        );
    }

    // --- validate_character_starting_spells ---

    fn make_character_definition(
        id: &str,
        name: &str,
        starting_spells: Vec<antares::domain::types::SpellId>,
    ) -> antares::domain::character_definition::CharacterDefinition {
        use antares::domain::character::{Alignment, Sex};
        let mut def = antares::domain::character_definition::CharacterDefinition::new(
            id.to_string(),
            name.to_string(),
            "human".to_string(),
            "knight".to_string(),
            Sex::Male,
            Alignment::Neutral,
        );
        def.starting_spells = starting_spells;
        def
    }

    #[test]
    fn test_validate_character_starting_spells_empty_characters_returns_passed() {
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_character_starting_spells(&[], &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Empty character list should yield a Passed result"
        );
    }

    #[test]
    fn test_validate_character_starting_spells_no_starting_spells_returns_passed() {
        let characters = vec![make_character_definition("hero", "Hero", vec![])];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_character_starting_spells(&characters, &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "Character with empty starting_spells should yield Passed"
        );
    }

    #[test]
    fn test_validate_character_starting_spells_valid_spell_ids_returns_passed() {
        let characters = vec![make_character_definition(
            "wizard",
            "Wizard",
            vec![0x0101, 0x0102],
        )];
        let spells = vec![make_spell(0x0101, 1), make_spell(0x0102, 2)];
        let results = validate_character_starting_spells(&characters, &spells);
        assert_eq!(results.len(), 1);
        assert!(
            results[0].is_passed(),
            "All valid starting spell IDs should yield Passed"
        );
    }

    #[test]
    fn test_validate_character_starting_spells_invalid_spell_id_returns_error() {
        let characters = vec![make_character_definition("wizard", "Wizard", vec![0x9999])];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_character_starting_spells(&characters, &spells);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Unknown starting spell ID should produce an error"
        );
        assert!(
            results
                .iter()
                .any(|r| r.message.contains("unknown spell ID")),
            "Error message should mention the unknown spell ID"
        );
        assert!(
            results.iter().any(|r| r.message.contains("Wizard")),
            "Error message should include the character name"
        );
        assert!(
            results.iter().any(|r| r.message.contains("wizard")),
            "Error message should include the character ID"
        );
    }

    #[test]
    fn test_validate_character_starting_spells_error_contains_spell_id() {
        let bad_spell_id: antares::domain::types::SpellId = 0xDEAD;
        let characters = vec![make_character_definition(
            "cleric_id",
            "Cleric Name",
            vec![bad_spell_id],
        )];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_character_starting_spells(&characters, &spells);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Unknown spell ID should produce an error"
        );
        assert!(
            results
                .iter()
                .any(|r| r.message.contains(&bad_spell_id.to_string())),
            "Error message should contain the unknown spell ID value"
        );
    }

    #[test]
    fn test_validate_character_starting_spells_multiple_characters_one_invalid() {
        let characters = vec![
            make_character_definition("valid_char", "Valid Char", vec![0x0101]),
            make_character_definition("bad_char", "Bad Char", vec![0x9999]),
        ];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_character_starting_spells(&characters, &spells);
        // Should have one error for the bad reference
        let errors: Vec<_> = results.iter().filter(|r| r.is_error()).collect();
        assert_eq!(
            errors.len(),
            1,
            "Only the invalid reference should produce an error"
        );
        assert!(
            errors[0].message.contains("Bad Char"),
            "Error should name the character with the invalid spell"
        );
    }

    #[test]
    fn test_validate_character_starting_spells_multiple_invalid_spell_ids_in_one_character() {
        let characters = vec![make_character_definition(
            "multi_bad",
            "Multi Bad",
            vec![0x8888, 0x9999],
        )];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_character_starting_spells(&characters, &spells);
        let errors: Vec<_> = results.iter().filter(|r| r.is_error()).collect();
        assert_eq!(
            errors.len(),
            2,
            "Each invalid spell ID should produce its own error"
        );
    }

    #[test]
    fn test_validate_character_starting_spells_empty_spell_list_with_references_returns_errors() {
        let characters = vec![make_character_definition("hero", "Hero", vec![0x0101])];
        let results = validate_character_starting_spells(&characters, &[]);
        assert!(
            results.iter().any(|r| r.is_error()),
            "Spell reference against empty spell list should produce error"
        );
    }

    #[test]
    fn test_validate_character_starting_spells_uses_characters_category() {
        let characters = vec![make_character_definition("hero", "Hero", vec![0x9999])];
        let spells = vec![make_spell(0x0101, 1)];
        let results = validate_character_starting_spells(&characters, &spells);
        assert!(
            results
                .iter()
                .filter(|r| r.is_error())
                .all(|r| r.category == ValidationCategory::Characters),
            "All errors should use the Characters validation category"
        );
    }

    // ── Phase 5: NPC Stock Template Validation ────────────────────────────────

    /// A known (valid) stock template reference must not produce any error
    /// results.  This covers the cache-invalidation fix: even when called with
    /// a freshly-synced template snapshot the pure function must recognise the
    /// reference and emit only a Passed result.
    #[test]
    fn test_validation_known_stock_template_not_flagged() {
        use antares::domain::world::NpcDefinition;
        use antares::domain::world::npc_runtime::MerchantStockTemplate;

        let template = MerchantStockTemplate {
            id: "basic_goods".to_string(),
            entries: vec![],
            magic_item_pool: vec![],
            magic_slot_count: 0,
            magic_refresh_days: 7,
            description: String::new(),
        };

        let mut npc = NpcDefinition::new("merchant_tom", "Tom the Merchant", "tom.png");
        npc.is_merchant = true;
        npc.stock_template = Some("basic_goods".to_string());

        let results = validate_npc_stock_template_refs(&[npc], &[template]);

        assert!(
            results.iter().all(|r| !r.is_error()),
            "known stock template must not produce an error, got: {:?}",
            results.iter().map(|r| &r.message).collect::<Vec<_>>()
        );
        assert!(
            results.iter().any(|r| r.is_passed()),
            "valid stock template reference must produce a Passed result"
        );
    }

    /// An NPC that references a template id that does not exist in the campaign
    /// must be flagged with an error that identifies both the NPC and the
    /// unknown template id.
    #[test]
    fn test_validation_unknown_stock_template_is_flagged() {
        use antares::domain::world::NpcDefinition;
        use antares::domain::world::npc_runtime::MerchantStockTemplate;

        // The campaign only knows about "real_goods"; the NPC references
        // "missing_template" which is not in the collection.
        let template = MerchantStockTemplate {
            id: "real_goods".to_string(),
            entries: vec![],
            magic_item_pool: vec![],
            magic_slot_count: 0,
            magic_refresh_days: 7,
            description: String::new(),
        };

        let mut npc = NpcDefinition::new("merchant_bad", "Bad Merchant", "bad.png");
        npc.is_merchant = true;
        npc.stock_template = Some("missing_template".to_string());

        let results = validate_npc_stock_template_refs(&[npc], &[template]);

        assert!(
            results
                .iter()
                .any(|r| r.is_error() && r.message.contains("missing_template")),
            "unknown stock template must produce an error mentioning the template id, got: {:?}",
            results.iter().map(|r| &r.message).collect::<Vec<_>>()
        );
        assert!(
            results
                .iter()
                .any(|r| r.is_error() && r.message.contains("merchant_bad")),
            "error message must mention the NPC id, got: {:?}",
            results.iter().map(|r| &r.message).collect::<Vec<_>>()
        );
        assert!(
            results.iter().all(|r| !r.is_passed()),
            "unknown stock template must not produce a Passed result"
        );
    }

    fn make_trainable_skill(id: &str) -> antares::domain::skills::SkillDefinition {
        antares::domain::skills::SkillDefinition {
            id: id.to_string(),
            name: id.to_string(),
            category: antares::domain::skills::SkillCategory::Utility,
            description: String::new(),
            scaling: antares::domain::skills::SkillScalingMode::Flat,
            max_rank: 10,
            is_trainable: true,
        }
    }

    fn make_valid_skill_trainer_fixture() -> (
        antares::domain::world::NpcDefinition,
        antares::domain::dialogue::DialogueTree,
        antares::domain::skills::SkillDefinition,
    ) {
        let mut npc =
            antares::domain::world::NpcDefinition::new("skill_sage", "Skill Sage", "sage.png");
        npc.is_skill_trainer = true;
        npc.trainable_skill_ids = vec!["perception".to_string()];
        npc.dialogue_id = Some(1);
        let dialogue = antares::domain::dialogue::DialogueTree::standard_skill_trainer_template(
            1,
            "skill_sage",
            "Skill Sage",
        );
        (npc, dialogue, make_trainable_skill("perception"))
    }

    // --- Phase 10: NPC skill trainer validation ---

    #[test]
    fn test_validate_npc_skill_trainer_rejects_unknown_skill() {
        let (mut npc, dialogue, skill) = make_valid_skill_trainer_fixture();
        npc.trainable_skill_ids = vec!["missing_skill".to_string()];
        let results = validate_npc_skill_trainer_refs(&[npc], &[dialogue], &[skill]);
        assert!(
            results
                .iter()
                .any(|r| r.is_error() && r.message.contains("missing_skill"))
        );
    }

    #[test]
    fn test_validate_npc_skill_trainer_rejects_non_trainable_skill() {
        let (npc, dialogue, mut skill) = make_valid_skill_trainer_fixture();
        skill.is_trainable = false;
        let results = validate_npc_skill_trainer_refs(&[npc], &[dialogue], &[skill]);
        assert!(
            results
                .iter()
                .any(|r| r.is_error() && r.message.contains("not trainable"))
        );
    }

    #[test]
    fn test_validate_npc_skill_trainer_rejects_empty_skill_list() {
        let (mut npc, dialogue, skill) = make_valid_skill_trainer_fixture();
        npc.trainable_skill_ids.clear();
        let results = validate_npc_skill_trainer_refs(&[npc], &[dialogue], &[skill]);
        assert!(
            results
                .iter()
                .any(|r| r.is_error() && r.message.contains("at least one"))
        );
    }

    #[test]
    fn test_validate_npc_skill_trainer_rejects_invalid_fee_multiplier() {
        let (mut npc, dialogue, skill) = make_valid_skill_trainer_fixture();
        npc.skill_training_fee_multiplier = Some(0.0);
        let results = validate_npc_skill_trainer_refs(&[npc], &[dialogue], &[skill]);
        assert!(
            results
                .iter()
                .any(|r| r.is_error() && r.message.contains("fee multiplier"))
        );
    }

    #[test]
    fn test_validate_npc_skill_trainer_rejects_max_rank_above_skill_cap() {
        let (mut npc, dialogue, skill) = make_valid_skill_trainer_fixture();
        npc.skill_training_max_rank = Some(skill.max_rank + 1);
        let results = validate_npc_skill_trainer_refs(&[npc], &[dialogue], &[skill]);
        assert!(
            results
                .iter()
                .any(|r| r.is_error() && r.message.contains("exceeds"))
        );
    }

    #[test]
    fn test_validate_open_skill_training_rejects_unknown_npc() {
        use antares::domain::dialogue::{DialogueAction, DialogueNode, DialogueTree};
        let skill = make_trainable_skill("perception");
        let mut tree = DialogueTree::new(1, "Broken".to_string(), 1);
        let mut node = DialogueNode::new(1, "Open missing trainer.");
        node.add_action(DialogueAction::OpenSkillTraining {
            npc_id: "missing_trainer".to_string(),
        });
        tree.add_node(node);
        let results = validate_npc_skill_trainer_refs(&[], &[tree], &[skill]);
        assert!(
            results
                .iter()
                .any(|r| r.is_error() && r.message.contains("unknown NPC"))
        );
    }

    #[test]
    fn test_validate_open_skill_training_rejects_non_skill_trainer_npc() {
        use antares::domain::dialogue::{DialogueAction, DialogueNode, DialogueTree};
        let skill = make_trainable_skill("perception");
        let npc = antares::domain::world::NpcDefinition::new("villager", "Villager", "v.png");
        let mut tree = DialogueTree::new(1, "Broken".to_string(), 1);
        let mut node = DialogueNode::new(1, "Open non-trainer.");
        node.add_action(DialogueAction::OpenSkillTraining {
            npc_id: "villager".to_string(),
        });
        tree.add_node(node);
        let results = validate_npc_skill_trainer_refs(&[npc], &[tree], &[skill]);
        assert!(
            results
                .iter()
                .any(|r| r.is_error() && r.message.contains("non-skill-trainer"))
        );
    }
}
