-- A cluster adds nodes by itself, so its token works more than once, until it is removed.
ALTER TABLE enroll_tokens
    ADD COLUMN id bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    ADD COLUMN reusable boolean NOT NULL DEFAULT false,
    ADD COLUMN created_at timestamptz NOT NULL DEFAULT now();

INSERT INTO alert_rules (name, severity, metric, op, threshold, for_seconds) VALUES
    ('Kubernetes node not ready', 'crit', 'kube_node_ok', 'below', 1, 120),
    ('Kubernetes workload lacks pods', 'warn', 'kube_workload_ok', 'below', 1, 300),
    ('Kubernetes pods failing', 'crit', 'kube_pods_failing', 'above', 0, 120),
    ('Kubernetes container ran out of memory', 'warn', 'kube_oom_kills', 'above', 0, 0),
    ('Kubernetes API does not answer', 'crit', 'kube_api_ok', 'below', 1, 120),
    ('Kubernetes volume nearly full', 'warn', 'volume_used_percent', 'above', 90, 300);
