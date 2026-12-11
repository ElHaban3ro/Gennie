-- El perfil de planificación tiene identidad y configuración propias.
INSERT INTO employees (
    id, name, role, provider, revision, enabled, model, effort,
    personality, instructions, read_files, write_files, run_commands, local_actions
)
SELECT 'ca2web_boss', 'Ca2Web Boss', 'helper', 'codex_chatgpt', 1, 0, 'gpt-6.2-sol', 'medium',
       '', '', 0, 0, 0, 0
WHERE NOT EXISTS (SELECT 1 FROM employees WHERE id='ca2web_boss');
