-- Registra el perfil de Ca2Web en el catálogo sin habilitar su ejecución.
INSERT INTO employees (
    id, name, role, provider, revision, enabled, model, effort,
    personality, instructions, read_files, write_files, run_commands, local_actions
)
VALUES (
    'ca2web', 'Ca2Web', 'helper', 'codex_chatgpt', 1, 0, 'gpt-6.2-sol', 'medium',
    '', '', 0, 0, 0, 0
);
