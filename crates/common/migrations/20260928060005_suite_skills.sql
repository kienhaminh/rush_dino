-- The bundled skill a suite ships with; at most one suite per skill.
ALTER TABLE benchmark_suites ADD COLUMN skill TEXT;
CREATE UNIQUE INDEX idx_benchmark_suites_skill ON benchmark_suites(skill) WHERE skill IS NOT NULL;
