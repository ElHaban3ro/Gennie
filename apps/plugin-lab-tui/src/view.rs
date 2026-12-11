use crate::screen::{BatchTest, Comparison, Field, InfoTab, Jobs, Screen, activity_time};
use gennie_plugin_lab::{
    ArtifactFormat, Attempt, CA2WEB_DOM_ACCESS, Ca2WebCheckStatus, HISTORICAL_TOOL_ACCESS, Method,
    QualityTag, Run, TOOL_ACCESS, has_browser_access,
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{Block, Cell, Clear, Paragraph, Row, Table, Wrap},
};

const ACCENT: Color = Color::Rgb(248, 204, 88);
const MUTED: Color = Color::Rgb(156, 166, 182);
const BORDER: Color = Color::Rgb(95, 111, 131);
const SELECTION: Color = Color::Rgb(58, 62, 72);

const BROWSER_BUTTON: &str = "[ B Abrir Gennie Web ]";
const RUN_ALL_BUTTON: &str = "[ S Ejecutar todos ]";
const CA2WEB_BUTTON: &str = "[ C Ejecutar Ca2Web ]";
const TEST_ALL_BUTTON: &str = "[ T Probar todos ]";
const TEST_BATCHES_BUTTON: &str = "[ T Probar lotes ]";
const COMPACT_METHOD_WIDTH: u16 = 13;
const FULL_METHOD_WIDTH: u16 = 20;

pub fn test_all_button(area: Rect) -> Rect {
    if area.width < 58 || area.height < 20 {
        return Rect::default();
    }
    let width = TEST_ALL_BUTTON.len() as u16;
    Rect::new(area.right() - width - 1, area.bottom() - 2, width, 1)
}

pub fn ca2web_button(area: Rect) -> Rect {
    if area.width < 58 || area.height < 20 {
        return Rect::default();
    }
    let width = CA2WEB_BUTTON.len() as u16;
    Rect::new(area.right().saturating_sub(width + 1), area.y + 3, width, 1)
}

pub fn run_all_button(area: Rect) -> Rect {
    if area.width < 58 || area.height < 20 {
        return Rect::default();
    }
    let width = RUN_ALL_BUTTON.len() as u16;
    Rect::new(area.right().saturating_sub(width + 1), area.y + 2, width, 1)
}

pub fn browser_button(area: Rect) -> Rect {
    if area.width < 58 || area.height < 20 {
        return Rect::default();
    }
    let width = BROWSER_BUTTON.len() as u16;
    Rect::new(area.right().saturating_sub(width + 1), area.y + 1, width, 1)
}

pub fn draw(frame: &mut Frame, screen: &mut Screen, message: &str, model: &str) {
    let area = frame.area();
    if area.width < 58 || area.height < 20 {
        frame.render_widget(
            Paragraph::new("Amplía la terminal a 58 × 20. Ctrl+C sale del banco.")
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let [header, content, feedback, controls] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(2),
    ])
    .horizontal_margin(1)
    .areas(area);
    let location = match screen {
        Screen::Tasks(..) | Screen::BatchForm(..) => "Tareas",
        Screen::Task(..) => "Tareas / Ficha",
        Screen::Plugins(..) => "Plugins",
        Screen::Run(..) => "Intento / Métodos",
        Screen::Working(..) | Screen::BatchWorking(..) => "Plugins / Generación",
        Screen::MethodResult(result) if result.preview.is_some() => "Resultado / Rutina",
        Screen::MethodResult(..) => "Intento / Resultado",
        Screen::RecipeForm(..) | Screen::Testing(..) => "Rutina / Prueba",
        Screen::Comparing(..) => "Intento / Probar todos",
        Screen::BatchResults(..) => "Tareas / Lotes",
        Screen::RoutineEdit(..) => "Rutina / Editar JavaScript",
        Screen::ConstructionPrompt(..) => "Ajustes / Prompt común",
        Screen::CodexInfo(..) => "Intento / Configuración",
        Screen::Document {
            label: " Resultado de la rutina " | " La prueba no se completó ",
            ..
        } => "Receta / Resultado",
        Screen::Document { .. } => "Resultado / Código",
        Screen::Edit(..) => "Tareas / Formulario",
        Screen::Remove(..) => "Tareas / Eliminar",
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            "Gennie".fg(ACCENT).bold(),
            " / Banco de plugins / ".fg(MUTED),
            location.bold(),
        ])),
        header,
    );
    if screen.can_open_browser() {
        frame.render_widget(
            Paragraph::new(BROWSER_BUTTON)
                .fg(ACCENT)
                .bg(SELECTION)
                .bold(),
            browser_button(area),
        );
    }
    if !message.is_empty() {
        frame.render_widget(Paragraph::new(message).fg(Color::LightRed), feedback);
    }

    let help = match screen {
        Screen::Tasks(tasks, state) | Screen::BatchForm(tasks, state, _) => {
            let [config_area, content] =
                Layout::vertical([Constraint::Length(2), Constraint::Min(4)]).areas(content);
            let button = run_all_button(area);
            frame.render_widget(
                Paragraph::new(format!("Codex independiente · {model}")).fg(MUTED),
                Rect {
                    width: button.x.saturating_sub(config_area.x + 1),
                    ..config_area
                },
            );
            if !tasks.is_empty() {
                frame.render_widget(
                    Paragraph::new(RUN_ALL_BUTTON)
                        .fg(ACCENT)
                        .bg(SELECTION)
                        .bold(),
                    button,
                );
                frame.render_widget(
                    Paragraph::new(CA2WEB_BUTTON)
                        .fg(ACCENT)
                        .bg(SELECTION)
                        .bold(),
                    ca2web_button(area),
                );
            }
            let compact = area.width < 88;
            let rows = tasks.iter().map(|task| {
                Row::new([
                    Cell::from(task.title.as_str()),
                    attempt_cell(task.latest.as_ref(), compact, ("Generado", "Gen.")),
                    attempt_cell(task.latest_gennie.as_ref(), compact, ("Generado", "Gen.")),
                    attempt_cell(task.latest_ca2web.as_ref(), compact, ("Analizado", "Anál.")),
                ])
            });
            let widths = if compact {
                [
                    Constraint::Min(7),
                    Constraint::Length(COMPACT_METHOD_WIDTH),
                    Constraint::Length(COMPACT_METHOD_WIDTH),
                    Constraint::Length(COMPACT_METHOD_WIDTH),
                ]
            } else {
                [
                    Constraint::Min(12),
                    Constraint::Length(FULL_METHOD_WIDTH),
                    Constraint::Length(FULL_METHOD_WIDTH),
                    Constraint::Length(FULL_METHOD_WIDTH),
                ]
            };
            let table = table(
                rows,
                widths,
                [
                    "Tarea",
                    if compact {
                        "Codex indep."
                    } else {
                        "Codex independiente"
                    },
                    "Gennie",
                    "Ca2Web",
                ],
            )
            .column_spacing(if compact { 2 } else { 3 })
            .block(panel(" Tareas ", BORDER));
            frame.render_stateful_widget(table, content, state);
            if tasks.is_empty() {
                empty(frame, content, "Pulsa A para añadir una tarea.");
            }
            [
                "Intro Abrir   R Codex   J Gennie   Tab Plugins",
                "A Añadir   E Editar   X Eliminar   G Prompt común",
            ]
        }
        Screen::Task(task, history, state, scroll) => {
            let compact = area.width < 64;
            let [request_area, actions, history_area] = Layout::vertical([
                Constraint::Length(5),
                Constraint::Length(3),
                Constraint::Min(4),
            ])
            .areas(content);
            document(
                frame,
                request_area,
                &format!(" Solicitud actual · v{} ", task.revision),
                &task.title,
                &task.prompt,
                scroll,
            );
            let mut action_lines = vec![Line::from(vec![
                "N Codex   J Gennie   C Ca2Web".fg(ACCENT).bold(),
                "   ·   Solicitud actual".fg(MUTED),
            ])];
            if let Some(group) = state.selected().and_then(|index| history.get(index)) {
                let run = group.primary();
                let label = if group.is_grouped() {
                    "Varios métodos"
                } else {
                    run.method.label()
                };
                action_lines.push(Line::from(format!(
                    "R Repetir #{} · {label}    Intro Ver resultado",
                    run.id
                )));
            }
            frame.render_widget(Paragraph::new(Text::from(action_lines)), actions);
            let rows = history.iter().map(|group| {
                let run = group.primary();
                let status = if group.is_grouped() {
                    let saved = group
                        .runs()
                        .iter()
                        .filter(|run| run.plugin.is_some())
                        .count();
                    format!("{saved}/{} plugins", group.runs().len())
                } else {
                    build_status(Some(run)).into()
                };
                let label = if group.is_grouped() {
                    "Varios"
                } else {
                    match run.method {
                        Method::Codex => "Codex",
                        method => method.label(),
                    }
                };
                Row::new([
                    format!("#{}", run.id),
                    status,
                    label.into(),
                    format!("v{}", run.revision),
                    run.created_at
                        .get(..if compact { 16 } else { 19 })
                        .unwrap_or(&run.created_at)
                        .replace('T', " "),
                    run.repeated_from
                        .map_or_else(|| "—".into(), |id| format!("#{id}")),
                ])
            });
            frame.render_stateful_widget(
                table(
                    rows,
                    [
                        Constraint::Length(7),
                        Constraint::Length(15),
                        Constraint::Length(7),
                        Constraint::Length(4),
                        Constraint::Length(if compact { 16 } else { 19 }),
                        Constraint::Fill(1),
                    ],
                    ["Intento", "Estado", "Método", "Ver.", "Fecha UTC", "Repite"],
                )
                .block(panel(" Intentos anteriores ", BORDER)),
                history_area,
                state,
            );
            if history.is_empty() {
                empty(frame, history_area, "Todavía no hay intentos.");
            }
            [
                if history.is_empty() {
                    "N Generar   E Editar"
                } else {
                    "↑↓ Intento   Intro Ver   E Editar"
                },
                "H Herramientas   P Prompt   G Prompt común   Esc Volver",
            ]
        }
        Screen::Plugins(plugins, state) => {
            let rows = plugins.iter().map(|plugin| {
                Row::new([
                    format!("#{} · {}", plugin.run_id, plugin.name),
                    plugin.method.label().into(),
                    plugin.model.clone(),
                ])
            });
            frame.render_stateful_widget(
                table(
                    rows,
                    [
                        Constraint::Min(8),
                        Constraint::Length(19),
                        Constraint::Length(16),
                    ],
                    ["Plugin", "Creado por", "Modelo"],
                )
                .block(panel(" Plugins ", BORDER)),
                content,
                state,
            );
            if plugins.is_empty() {
                empty(frame, content, "Los plugins generados aparecen aquí.");
            }
            [
                "↑↓ Seleccionar   Intro Abrir   Tab Tareas   Q Salir",
                "F5 Actualizar",
            ]
        }
        Screen::Run(group, _, state) => {
            let run = group.primary();
            let [meta, results_area] =
                Layout::vertical([Constraint::Length(4), Constraint::Min(6)]).areas(content);
            let repeat = run
                .repeated_from
                .map_or_else(String::new, |id| format!("  ·  Repite #{id}"));
            frame.render_widget(
                Paragraph::new(Text::from(vec![
                    Line::from(run.title.as_str()).bold(),
                    Line::from(format!(
                        "Intento #{}  ·  Versión {}{}",
                        run.id, run.revision, repeat
                    )),
                    Line::from(format!("UTC {}", run.created_at)).fg(MUTED),
                    Line::from(
                        state
                            .selected()
                            .map(|index| Method::ALL[index])
                            .and_then(|method| group.get(method))
                            .and_then(|run| {
                                run.attempt.as_ref().map(|attempt| {
                                    format!(
                                        "{} · modelo solicitado {}",
                                        run.method.label(),
                                        attempt.model
                                    )
                                })
                            })
                            .unwrap_or_default(),
                    )
                    .fg(MUTED),
                ])),
                meta,
            );
            let compact = area.width < 74;
            let rows = Method::ALL.into_iter().map(|method| {
                let label = if compact && method == Method::Codex {
                    "Codex indep."
                } else {
                    method.label()
                };
                let run = group.get(method);
                let time = run
                    .and_then(|run| run.attempt.as_ref())
                    .map_or_else(|| "—".into(), |attempt| elapsed(attempt.duration_ms));
                let check = run
                    .and_then(|run| run.check.as_ref())
                    .map_or("—", |check| ca2web_check_label(check.status));
                Row::new([label.into(), build_status(run).into(), check.into(), time])
            });
            frame.render_stateful_widget(
                table(
                    rows,
                    [
                        Constraint::Length(if compact { 12 } else { 20 }),
                        Constraint::Min(15),
                        Constraint::Length(14),
                        Constraint::Length(8),
                    ],
                    ["Método", "Estado", "Comprobación", "Tiempo"],
                )
                .block(panel(" Elige un método para ver su resultado ", BORDER)),
                results_area,
                state,
            );
            [
                "↑↓ Método   Intro Ver   R Ejecutar",
                "L Detalles y actividad   H Herramientas   P Prompt   Esc Volver",
            ]
        }
        Screen::Working(title, _, jobs) => working_panel(frame, content, title, model, jobs, None),
        Screen::BatchWorking(schedule) => {
            let (active, completed) = schedule.progress();
            let total = schedule.total;
            let limit = schedule.simultaneous;
            let title = schedule.title.clone();
            let (number, jobs) = schedule.selected_lot();
            let label = format!(
                "Lote {number} de {total} · Activos {active}/{limit} · Completados {completed}"
            );
            working_panel(frame, content, &title, model, jobs, Some(label))
        }
        Screen::MethodResult(result) => {
            let heading = format!(
                "{} · intento #{}",
                result.method.label(),
                result.group_run_id
            );
            let [meta, body] =
                Layout::vertical([Constraint::Length(3), Constraint::Min(4)]).areas(content);
            let model_line = Line::from(
                result
                    .model
                    .as_ref()
                    .map_or_else(String::new, |model| format!("Modelo solicitado · {model}")),
            )
            .fg(MUTED);
            if let Some(artifact) = &result.artifact {
                frame.render_widget(
                    Paragraph::new(Text::from(vec![
                        Line::from(heading).fg(ACCENT),
                        Line::from(artifact.name.as_str()).bold(),
                        model_line,
                    ])),
                    meta,
                );
                if let Some(preview) = &mut result.preview
                    && let Some(function) = result
                        .selection
                        .selected()
                        .and_then(|index| artifact.functions.get(index))
                {
                    let [manifest, routine] = if body.width >= 100 {
                        Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)])
                            .spacing(1)
                            .areas(body)
                    } else {
                        Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).areas(body)
                    };
                    document_in_panel(
                        frame,
                        manifest,
                        panel(
                            " Manifiesto JSON ",
                            if preview.manifest_focused {
                                ACCENT
                            } else {
                                BORDER
                            },
                        ),
                        "",
                        &clean(&artifact.source),
                        &mut preview.manifest_scroll,
                    );
                    document_in_panel(
                        frame,
                        routine,
                        panel(
                            " Rutina JavaScript ",
                            if preview.manifest_focused {
                                BORDER
                            } else {
                                ACCENT
                            },
                        ),
                        &function.name,
                        &clean(
                            function
                                .implementation
                                .as_deref()
                                .unwrap_or("Código no disponible"),
                        ),
                        &mut preview.routine_scroll,
                    );
                    [
                        "Tab Cambiar panel   ↑↓ Desplazar   Esc Volver",
                        "E Editar JS   T Probar función",
                    ]
                } else {
                    let recipes = artifact.format == ArtifactFormat::LabJavascript;
                    let rows = artifact.functions.iter().map(|function| {
                        let status = if !recipes {
                            "—"
                        } else if function.verified {
                            "Ejecutada"
                        } else {
                            "Pendiente"
                        };
                        Row::new([
                            function.name.clone(),
                            status.into(),
                            clean(&function.description).replace('\n', " "),
                        ])
                    });
                    frame.render_stateful_widget(
                        table(
                            rows,
                            [
                                Constraint::Min(15),
                                Constraint::Length(12),
                                Constraint::Percentage(46),
                            ],
                            ["Función", "Prueba", "Qué hace"],
                        )
                        .block(panel(" Funciones generadas ", BORDER)),
                        body,
                        &mut result.selection,
                    );
                    if artifact.functions.is_empty() {
                        empty(
                            frame,
                            body,
                            "Este intento guardó el código como un módulo completo.",
                        );
                    }
                    [
                        if artifact.functions.is_empty() {
                            "M Ver código guardado"
                        } else {
                            if recipes {
                                "Intro JSON + JS   E Editar   T Probar   M JSON"
                            } else {
                                "↑↓ Elegir función   Intro Ver   M Ver artefacto"
                            }
                        },
                        "Esc Volver",
                    ]
                }
            } else {
                let (status, note) = match &result.error {
                    Some(error) => ("No se pudo ejecutar", error.as_str()),
                    None if result.has_analysis => (
                        "Análisis guardado",
                        "Este intento no generó funciones. Vuelve al intento y pulsa L para ver el análisis.",
                    ),
                    None => (
                        "Sin ejecutar",
                        "No hay funciones generadas para este método.",
                    ),
                };
                frame.render_widget(
                    Paragraph::new(Text::from(vec![Line::from(heading).fg(ACCENT), model_line])),
                    meta,
                );
                frame.render_widget(
                    Paragraph::new(format!("{status}\n\n{note}"))
                        .block(panel(" Resultado ", BORDER))
                        .wrap(Wrap { trim: true }),
                    body,
                );
                ["Esc Volver", ""]
            }
        }
        Screen::ConstructionPrompt(draft) => {
            field(
                frame,
                content,
                " Prompt de construcción · todos los métodos ",
                &draft.field,
                true,
            );
            [
                "Ctrl+S Guardar   Esc Cancelar",
                "Se añade a cada solicitud de generación",
            ]
        }
        Screen::Comparing(comparison) => comparison_panel(frame, content, comparison),
        Screen::BatchResults(results) => {
            if let Some(comparison) = results.comparison_mut() {
                comparison_panel(frame, content, comparison)
            } else {
                let [heading, summary] =
                    Layout::vertical([Constraint::Length(3), Constraint::Min(4)]).areas(content);
                let status = match results.progress() {
                    Some((current, total)) => format!("Probando lote {current} de {total}"),
                    None => format!("{} lotes guardados", results.items.len()),
                };
                frame.render_widget(
                    Paragraph::new(vec![
                        Line::from(results.title.as_str()).bold(),
                        Line::from(status).fg(ACCENT),
                    ]),
                    heading,
                );
                let rows = results.items.iter().enumerate().map(|(index, item)| {
                    let statuses = match &item.result {
                        BatchTest::Pending => ["Sin probar"; 3],
                        BatchTest::Compared(comparison) => comparison
                            .columns
                            .each_ref()
                            .map(|column| column.test_status()),
                        BatchTest::Failed(_) => ["Error al iniciar"; 3],
                    };
                    Row::new([
                        Cell::from((index + 1).to_string()),
                        Cell::from(format!("#{}", item.run_id)),
                        Cell::from(statuses[0]),
                        Cell::from(statuses[1]),
                        Cell::from(statuses[2]),
                    ])
                });
                frame.render_stateful_widget(
                    table(
                        rows,
                        [
                            Constraint::Length(5),
                            Constraint::Length(8),
                            Constraint::Fill(1),
                            Constraint::Fill(1),
                            Constraint::Fill(1),
                        ],
                        [
                            "Lote",
                            "Intento",
                            if summary.width < 90 {
                                "Codex"
                            } else {
                                "Codex independiente"
                            },
                            "Gennie",
                            "Ca2Web",
                        ],
                    )
                    .block(panel(" Resultados de la serie ", BORDER)),
                    summary,
                    &mut results.selection,
                );
                [
                    "↑↓ Lote   Intro Ver resultado",
                    if results.running() {
                        "Esc Cancelar pruebas"
                    } else {
                        "Esc Historial"
                    },
                ]
            }
        }
        Screen::RoutineEdit(draft) => {
            field(
                frame,
                content,
                &format!(" Editar {} · JavaScript ", draft.name),
                &draft.field,
                true,
            );
            [
                "Ctrl+S Guardar   Esc Cancelar",
                "Editar el código reinicia el estado de la prueba",
            ]
        }
        Screen::RecipeForm(draft) => {
            let hints_height = (draft.hints.len() as u16).clamp(1, 5) + 2;
            let [heading, hints, arguments] = Layout::vertical([
                Constraint::Length(2),
                Constraint::Length(hints_height),
                Constraint::Min(4),
            ])
            .areas(content);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    "Probar función · ".fg(ACCENT),
                    draft.name.as_str().bold(),
                ])),
                heading,
            );
            let help = if draft.hints.is_empty() {
                "Esta función no requiere argumentos.".into()
            } else {
                draft.hints.join("\n")
            };
            frame.render_widget(
                Paragraph::new(help).block(panel(" Parámetros de la función ", BORDER)),
                hints,
            );
            field(
                frame,
                arguments,
                " Argumentos · objeto JSON ",
                &draft.args,
                draft.editing,
            );
            if draft.editing {
                ["Tab / Esc Terminar edición", "Después, R ejecuta la prueba"]
            } else {
                [
                    "R Ejecutar   E Editar argumentos   B Navegador",
                    "Esc Volver",
                ]
            }
        }
        Screen::Testing(draft, worker) => {
            let status = if worker.is_cancelled() {
                "Cancelando prueba…"
            } else {
                "Ejecutando solo esta función…"
            };
            frame.render_widget(
                Paragraph::new(format!("{}\n\n{status}", draft.name))
                    .block(panel(" Ejecutando JavaScript del banco ", ACCENT))
                    .wrap(Wrap { trim: true }),
                content,
            );
            ["Esc Cancelar   Ctrl+C Salir", ""]
        }
        Screen::CodexInfo(info) => {
            let [meta, body] =
                Layout::vertical([Constraint::Length(3), Constraint::Min(4)]).areas(content);
            let tab = |label: &'static str, selected| {
                if selected {
                    label.fg(ACCENT).bold().underlined()
                } else {
                    label.fg(MUTED)
                }
            };
            frame.render_widget(
                Paragraph::new(Text::from(vec![
                    Line::from(info.title.as_str()).bold(),
                    Line::from(info.model.as_ref().map_or_else(
                        || "Modelo solicitado · Sin registro".into(),
                        |model| format!("Modelo solicitado · {model}"),
                    ))
                    .fg(MUTED),
                    Line::from(vec![
                        tab("H  Herramientas", info.tab == InfoTab::Tools),
                        "    ".into(),
                        tab("P  Prompt completo", info.tab == InfoTab::Prompt),
                    ]),
                ])),
                meta,
            );
            if info.tab == InfoTab::Tools {
                let browser_access =
                    info.method == Method::Gennie || has_browser_access(&info.prompt);
                let access = if info.method == Method::Ca2Web
                    && browser_access
                    && info.prompt.split_once("\n\nSolicitud:\n").is_some_and(
                        |(instructions, _)| {
                            instructions
                                .lines()
                                .any(|line| line.starts_with(CA2WEB_DOM_ACCESS))
                        },
                    ) {
                    &[
                        ("Abrir y navegar", "Disponible"),
                        ("Capturas de pestaña", "Disponible"),
                        ("Inspección puntual DOM", "Tras la captura"),
                    ]
                } else if info.method == Method::Ca2Web && browser_access {
                    &[
                        ("Abrir y navegar", "Disponible"),
                        ("Capturas de pestaña", "Disponible"),
                    ]
                } else if browser_access {
                    TOOL_ACCESS
                } else if info.model.is_some() {
                    HISTORICAL_TOOL_ACCESS
                } else {
                    &[]
                };
                let [tools_area, details] =
                    Layout::vertical([Constraint::Length(9), Constraint::Min(2)]).areas(body);
                frame.render_widget(
                    table(
                        access
                            .iter()
                            .copied()
                            .chain(
                                (info.method == Method::Gennie)
                                    .then_some(("Entregar al banco", "Disponible")),
                            )
                            .map(|(tool, access)| {
                                Row::new([Cell::from(tool), Cell::from(access).fg(MUTED)])
                            }),
                        [Constraint::Length(26), Constraint::Fill(1)],
                        ["Herramienta", "Acceso"],
                    )
                    .column_spacing(3)
                    .block(panel(" Herramientas de generación ", BORDER)),
                    tools_area,
                );
                frame.render_widget(
                    Paragraph::new(if access.is_empty() {
                        "Este intento no tiene un inventario de herramientas."
                    } else if browser_access {
                        "Sesión efímera · perfil compartido de Gennie Web.\nB Abre Gennie Web para iniciar sesión."
                    } else {
                        "Este intento se ejecutó antes de conectar el navegador del banco."
                    }).wrap(Wrap { trim: true }),
                    details,
                );
            } else {
                document(
                    frame,
                    body,
                    " Prompt de generación ",
                    "",
                    &info.prompt,
                    &mut info.scroll,
                );
            }
            [
                "Tab Cambiar vista   ↑↓ Desplazar   Esc Volver",
                "B Abrir navegador del banco",
            ]
        }
        Screen::Document {
            label,
            title,
            text,
            scroll,
            ..
        } => {
            document(frame, content, label, title, &clean(text), scroll);
            ["↑↓ / RePág/AvPág Desplazar   Esc Volver", ""]
        }
        Screen::Edit(draft) => {
            let [title, body] =
                Layout::vertical([Constraint::Length(3), Constraint::Min(4)]).areas(content);
            field(
                frame,
                title,
                draft.heading(),
                &draft.title,
                !draft.editing_prompt,
            );
            field(
                frame,
                body,
                "Solicitud de la tarea",
                &draft.prompt,
                draft.editing_prompt,
            );
            [
                "Tab Cambiar campo   Intro Siguiente campo / Salto",
                "Ctrl+S Guardar   Esc Cancelar",
            ]
        }
        Screen::Remove(task) => {
            frame.render_widget(
                Paragraph::new(format!(
                    "¿Quitar «{}» de la lista de tareas?\n\nSus ejecuciones y plugins seguirán disponibles en el catálogo.",
                    task.title
                ))
                .block(panel(" Eliminar tarea ", ACCENT))
                .wrap(Wrap { trim: true }),
                content,
            );
            ["S Eliminar   N / Esc Cancelar", ""]
        }
    };
    let help = if let Screen::BatchForm(_, _, form) = screen {
        let width = 52.min(content.width);
        let height = 11;
        let popup = Rect::new(
            content.x + (content.width - width) / 2,
            content.y + (content.height - height) / 2,
            width,
            height,
        );
        let block = panel(" Ejecutar todos ", ACCENT);
        let [title, total, simultaneous, note] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(2),
        ])
        .areas(block.inner(popup));
        frame.render_widget(Clear, popup);
        frame.render_widget(block, popup);
        frame.render_widget(Paragraph::new(form.task.title.as_str().bold()), title);
        field(
            frame,
            total,
            " ¿Cuántos lotes? ",
            &form.total.field,
            !form.simultaneous_focused,
        );
        field(
            frame,
            simultaneous,
            " Lotes simultáneos ",
            &form.simultaneous.field,
            form.simultaneous_focused,
        );
        frame.render_widget(
            Paragraph::new("Cada lote crea un intento con los tres métodos.")
                .fg(MUTED)
                .wrap(Wrap { trim: true }),
            note,
        );
        ["Tab Cambiar campo   Intro Ejecutar   Esc Cancelar", ""]
    } else {
        help
    };
    let lines = help.map(|line| {
        let mut spans = Vec::new();
        for (index, action) in line
            .split("   ")
            .filter(|part| !part.is_empty())
            .enumerate()
        {
            if index > 0 {
                spans.push(Span::raw("   "));
            }
            let (key, label) = action.split_once(' ').unwrap_or((action, ""));
            spans.extend([key.fg(ACCENT).bold(), format!(" {label}").fg(MUTED)]);
        }
        Line::from(spans)
    });
    frame.render_widget(Paragraph::new(Text::from(lines.to_vec())), controls);
    if screen.can_test_all() {
        frame.render_widget(
            Paragraph::new(if matches!(screen, Screen::BatchResults(..)) {
                TEST_BATCHES_BUTTON
            } else {
                TEST_ALL_BUTTON
            })
            .fg(ACCENT)
            .bg(SELECTION)
            .bold(),
            test_all_button(area),
        );
    }
}

fn working_panel(
    frame: &mut Frame,
    content: Rect,
    title: &str,
    model: &str,
    jobs: &mut Jobs,
    batch: Option<String>,
) -> [&'static str; 2] {
    let parallel = jobs.entries.len() > 1;
    let [meta, log] = Layout::vertical([
        Constraint::Length(3 + u16::from(parallel) + u16::from(batch.is_some())),
        Constraint::Min(4),
    ])
    .areas(content);
    let agents = parallel.then(|| {
        let mut spans = Vec::new();
        for (index, job) in jobs.entries.iter().enumerate() {
            if index != 0 {
                spans.push("   ".into());
            }
            let label = job.method.label();
            let text = if content.width < 72 {
                label.to_owned()
            } else {
                format!("{label} · {}", job.status())
            };
            spans.push(if index == jobs.selected {
                text.fg(ACCENT).bold().underlined()
            } else {
                text.fg(MUTED)
            });
        }
        Line::from(spans)
    });
    let job = jobs.current_mut();
    let mut heading = vec![
        Line::from(title).bold(),
        Line::from(format!("Modelo solicitado · {model}")).fg(MUTED),
    ];
    if let Some(label) = &batch {
        heading.push(Line::from(label.as_str()).bold());
    }
    heading.extend(agents);
    let mut status = format!("{} · {}", job.method.label(), job.status());
    if let Some(elapsed) = job.elapsed_seconds() {
        status.push_str(&format!("   {}", activity_time(elapsed)));
    }
    heading.push(Line::from(status).fg(ACCENT));
    frame.render_widget(Paragraph::new(Text::from(heading)), meta);
    let entries = job.activity.snapshot();
    let mut lines = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if index != 0 {
            lines.push(Line::default());
        }
        lines.push(Line::from(vec![
            activity_time(entry.seconds).fg(MUTED),
            "  ".into(),
            entry.source.as_str().fg(ACCENT).bold(),
        ]));
        let message = clean(&entry.message);
        lines.extend(message.lines().map(|line| Line::from(line.to_owned())));
    }
    let block = panel(
        if job.scroll.is_none() {
            " Actividad en directo "
        } else {
            " Actividad · desplazada "
        },
        BORDER,
    );
    let inner = block.inner(log);
    let paragraph = Paragraph::new(Text::from(lines)).wrap(Wrap { trim: false });
    let bottom = paragraph
        .line_count(inner.width)
        .saturating_sub(inner.height.into());
    job.bottom = u16::try_from(bottom).unwrap_or(u16::MAX);
    let position = job.scroll.unwrap_or(job.bottom).min(job.bottom);
    if job.scroll.is_some() {
        job.scroll = Some(position);
    }
    frame.render_widget(block, log);
    frame.render_widget(paragraph.scroll((position, 0)), inner);
    if batch.is_some() {
        [
            "Tab Lote   ←→ Método   ↑↓ Desplazar",
            "Esc Cancelar lotes   Ctrl+C Salir",
        ]
    } else if parallel {
        [
            "←→ Cambiar agente   ↑↓ Desplazar   Fin Seguir",
            "Esc Cancelar todos   Ctrl+C Salir",
        ]
    } else {
        [
            "↑↓ Desplazar   Fin Seguir en directo   Esc Cancelar",
            "Ctrl+C Salir",
        ]
    }
}

fn comparison_panel(
    frame: &mut Frame,
    content: Rect,
    comparison: &mut Comparison,
) -> [&'static str; 2] {
    let [heading, results] =
        Layout::vertical([Constraint::Length(2), Constraint::Min(4)]).areas(content);
    frame.render_widget(Paragraph::new(comparison.title.as_str().bold()), heading);
    let columns: [Rect; 3] = Layout::horizontal([Constraint::Fill(1); 3])
        .spacing(1)
        .areas(results);
    for (index, (column, rect)) in comparison.columns.iter_mut().zip(columns).enumerate() {
        let label = if rect.width < 22 && column.method == Method::Codex {
            "Codex indep."
        } else {
            column.method.label()
        };
        let color = if index == comparison.active {
            ACCENT
        } else {
            BORDER
        };
        let title = format!(" {label} ");
        let text = clean(&column.text());
        let function = column.function_name().to_owned();
        document_in_panel(
            frame,
            rect,
            panel(&title, color),
            &function,
            &text,
            &mut column.scroll,
        );
    }
    if let Some(cursor) = comparison.tag_cursor {
        let column = &comparison.columns[comparison.active];
        let area = columns[comparison.active];
        let lines: Vec<_> = QualityTag::ALL
            .iter()
            .enumerate()
            .map(|(index, tag)| {
                let marker = if column.tags().contains(tag) {
                    "✓"
                } else {
                    "○"
                };
                let line = Line::from(format!("{marker} {}", tag.label()));
                if index == cursor {
                    line.bg(SELECTION).fg(ACCENT).bold()
                } else {
                    line
                }
            })
            .collect();
        let options = Paragraph::new(lines).wrap(Wrap { trim: true });
        let height = (options.line_count(area.width.saturating_sub(2)) as u16 + 2).min(area.height);
        let popup = Rect::new(
            area.x,
            area.y + (area.height - height) / 2,
            area.width,
            height,
        );
        frame.render_widget(Clear, popup);
        frame.render_widget(options.block(panel(" Etiquetas ", ACCENT)), popup);
        ["←→ / ↑↓ Elegir   Intro Marcar o quitar   Esc Cerrar", ""]
    } else if !comparison.started() {
        ["←→ Método   ↑↓ Función   Intro Probar todos", "Esc Volver"]
    } else {
        [
            if comparison.can_tag() {
                "←→ Método   ↑↓ Desplazar   Intro Etiquetas"
            } else {
                "←→ Método   ↑↓ Desplazar"
            },
            if comparison.running() {
                "Esc Cancelar"
            } else {
                "Esc Volver"
            },
        ]
    }
}

fn build_status(run: Option<&Run>) -> &'static str {
    let Some(run) = run else {
        return "Sin ejecutar";
    };
    match &run.attempt {
        Some(attempt) if attempt.failure.is_some() => "Falló",
        Some(_) if run.plugin.is_some() => "Plugin guardado",
        Some(_) if run.method == Method::Ca2Web => "Solo análisis",
        _ => "Sin resultado",
    }
}

fn ca2web_check_label(status: Ca2WebCheckStatus) -> &'static str {
    match status {
        Ca2WebCheckStatus::Blocked => "Impedimento",
        Ca2WebCheckStatus::BuildFailed => "Falló al crear",
        Ca2WebCheckStatus::NotRun => "Sin probar",
        Ca2WebCheckStatus::ExecutionFailed => "Prueba fallida",
        Ca2WebCheckStatus::TimedOut => "Tiempo agotado",
        Ca2WebCheckStatus::Interrupted => "Interrumpida",
        Ca2WebCheckStatus::Match => "Coincide",
        Ca2WebCheckStatus::Mismatch => "Difiere",
        Ca2WebCheckStatus::Inconclusive => "No concluyente",
    }
}

fn attempt_cell(attempt: Option<&Attempt>, compact: bool, success: (&str, &str)) -> Cell<'static> {
    match attempt {
        Some(attempt) if attempt.failure.is_some() => Cell::from(if compact {
            "Falló"
        } else {
            "No se pudo ejecutar"
        })
        .fg(Color::LightRed),
        Some(attempt) => {
            let time = elapsed(attempt.duration_ms);
            let (text, width) = if compact {
                (format!("{} {time}", success.1), COMPACT_METHOD_WIDTH)
            } else {
                (format!("{} · {time}", success.0), FULL_METHOD_WIDTH)
            };
            Cell::from(if text.chars().count() <= usize::from(width) {
                text
            } else {
                time
            })
        }
        None => Cell::from("Sin ejecutar").fg(MUTED),
    }
}

fn elapsed(ms: i64) -> String {
    format!("{}.{:01} s", ms / 1000, ms % 1000 / 100)
}

fn panel(title: &str, color: Color) -> Block<'_> {
    Block::bordered().title(title).border_style(color)
}

fn table<'a, const N: usize>(
    rows: impl IntoIterator<Item = Row<'a>>,
    widths: [Constraint; N],
    headers: [&'a str; N],
) -> Table<'a> {
    Table::new(rows, widths)
        .column_spacing(1)
        .header(Row::new(headers).style(Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)))
        .highlight_symbol("› ")
        .row_highlight_style(highlight())
}

fn highlight() -> Style {
    Style::new()
        .bg(SELECTION)
        .fg(Color::White)
        .add_modifier(Modifier::BOLD)
}

fn empty(frame: &mut Frame, area: Rect, message: &str) {
    if area.height >= 4 {
        frame.render_widget(
            Paragraph::new(message).fg(MUTED),
            Rect::new(area.x + 2, area.y + 2, area.width - 4, 1),
        );
    }
}

fn clean(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
        .collect::<String>()
        .replace('\t', "    ")
}

fn document(frame: &mut Frame, area: Rect, label: &str, title: &str, text: &str, offset: &mut u16) {
    document_in_panel(frame, area, panel(label, BORDER), title, text, offset);
}

fn document_in_panel(
    frame: &mut Frame,
    area: Rect,
    block: Block<'_>,
    title: &str,
    text: &str,
    offset: &mut u16,
) {
    let inner = block.inner(area);
    let paragraph = Paragraph::new(Text::from(
        Some(title)
            .filter(|title| !title.is_empty())
            .map(|title| Line::from(title).bold())
            .into_iter()
            .chain(text.lines().map(Line::from))
            .collect::<Vec<_>>(),
    ))
    .wrap(Wrap { trim: false });
    let max_offset = paragraph
        .line_count(inner.width)
        .saturating_sub(inner.height.into());
    *offset = (*offset).min(u16::try_from(max_offset).unwrap_or(u16::MAX));
    frame.render_widget(block, area);
    frame.render_widget(paragraph.scroll((*offset, 0)), inner);
}

fn field(frame: &mut Frame, area: Rect, label: &str, field: &Field, active: bool) {
    let block = panel(label, if active { ACCENT } else { BORDER });
    let inner = block.inner(area);
    let line = field.text[..field.cursor]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count();
    let line_start = field.text[..field.cursor]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let column = Span::raw(&field.text[line_start..field.cursor]).width();
    let vertical = line.saturating_sub(usize::from(inner.height.saturating_sub(1)));
    let horizontal = column.saturating_sub(usize::from(inner.width.saturating_sub(2)));
    let clip = (
        u16::try_from(vertical).unwrap_or(u16::MAX),
        u16::try_from(horizontal).unwrap_or(u16::MAX),
    );
    frame.render_widget(block, area);
    frame.render_widget(Paragraph::new(field.text.as_str()).scroll(clip), inner);
    if active {
        frame.set_cursor_position((
            inner.x + u16::try_from(column - horizontal).unwrap_or(0),
            inner.y + u16::try_from(line - vertical).unwrap_or(0),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gennie_plugin_lab::Task;
    use ratatui::{Terminal, backend::TestBackend, widgets::TableState};

    #[test]
    fn task_table_keeps_all_elapsed_times_visible() -> Result<(), std::convert::Infallible> {
        let attempt = |duration_ms| {
            Some(Attempt {
                model: "fixture".into(),
                duration_ms,
                failure: None,
            })
        };
        for width in [58, 74, 87, 88, 160] {
            let mut terminal = Terminal::new(TestBackend::new(width, 20))?;
            let mut screen = Screen::Tasks(
                vec![Task {
                    id: 1,
                    revision: 1,
                    title: "Seguimiento".into(),
                    prompt: String::new(),
                    latest: attempt(138_100),
                    latest_gennie: attempt(117_600),
                    latest_ca2web: attempt(95_400),
                }],
                TableState::default().with_selected(Some(0)),
            );
            terminal.draw(|frame| draw(frame, &mut screen, "", "fixture"))?;
            let text = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            for time in ["138.1 s", "117.6 s", "95.4 s"] {
                assert!(text.contains(time), "Falta {time} para un ancho de {width}");
            }
        }
        Ok(())
    }
}
