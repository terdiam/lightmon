INSERT INTO alert_rules (name, severity, metric, op, threshold, for_seconds) VALUES
    ('Address does not answer', 'crit', 'check_ok', 'below', 1, 120),
    ('Certificate ends soon', 'warn', 'certificate_days', 'below', 14, 0),
    ('Caddy upstream down', 'crit', 'caddy_upstream_ok', 'below', 1, 120),
    ('PHP pool does not answer', 'crit', 'php_fpm_ok', 'below', 1, 120),
    ('PHP requests waiting', 'warn', 'php_fpm_queue', 'above', 0, 300);
