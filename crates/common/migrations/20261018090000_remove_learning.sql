DROP TABLE learning_lessons;
DROP TABLE learning_issue_occurrences;
DROP TABLE learning_reviews;

DELETE FROM issues WHERE kind = 'learning_review';
DROP INDEX idx_global_learning_issue_key;
