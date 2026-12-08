// Verifica el dashboard con Chromium, una base propia y servicios de audio y proveedor apagados.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";

const root = path.resolve(import.meta.dirname, "../..");
const binary = path.resolve(process.argv[2] ?? path.join(root, "target/debug/gennie"));
const browserRoot = process.env.GENNIE_DASHBOARD_TEST_BROWSER ?? path.join(homedir(), "Library/Application Support/Gennie/browser");
process.env.PLAYWRIGHT_BROWSERS_PATH ??= path.join(browserRoot, "browsers");
const { chromium } = createRequire(path.join(browserRoot, "runtime-patchright-1.64.2/package.json"))("patchright");
const directory = await mkdtemp(path.join(tmpdir(), "gennie-dashboard-test-"));
const database = path.join(directory, "dashboard.sqlite3");
const config = path.join(directory, "gennie.env");
const sqlite = (code, ...args) => execFileSync("python3", ["-c", code, database, ...args], { encoding: "utf8" });
let server, browser;

async function start(requireToken = false) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !key.startsWith("GENNIE_") && !["OPENAI_API_KEY", "INWORLD_API_KEY"].includes(key)));
  const flags = requireToken ? ["--web-port", "0", "--web-auth"] : ["--web-port", "0"];
  server = spawn(binary, flags, {
    cwd: directory, env: { ...env, GENNIE_ENV: config }, stdio: ["ignore", "ignore", "pipe"],
  });
  const lines = createInterface({ input: server.stderr });
  const timer = setTimeout(() => server.kill("SIGTERM"), 10_000);
  try {
    for await (const line of lines) {
      const url = line.match(/^Abre Gennie en (http:\/\/127\.0\.0\.1:\d+\/(?:#access=[a-f0-9]{64})?)$/)?.[1];
      if (url) return new URL(url);
      if (line.startsWith("Gennie: ")) throw new Error(line);
    }
    throw new Error("Gennie terminó antes de servir el dashboard.");
  } finally {
    clearTimeout(timer);
    lines.close();
    server.stderr.resume();
  }
}

async function stop() {
  if (!server || server.exitCode !== null || server.signalCode !== null) return;
  const closed = once(server, "exit");
  server.kill("SIGTERM");
  const timer = setTimeout(() => server.kill("SIGKILL"), 5_000);
  try { assert.deepEqual(await closed, [0, null]); }
  finally { clearTimeout(timer); }
}

function seed() {
  sqlite(`
import hashlib, sqlite3, sys
from pathlib import Path
db = sqlite3.connect(sys.argv[1])
original = Path(sys.argv[2]).read_bytes()
db.executescript(original.decode())
db.executescript("CREATE TABLE _soc_migrations_bootstrap(version INTEGER PRIMARY KEY, checksum TEXT NOT NULL, applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')))")
db.execute("INSERT INTO _soc_migrations_bootstrap(version,checksum) VALUES(1,?)", (hashlib.sha256(original).hexdigest(),))
all_modules = "presence configs employees live assignments llm transcription tts browser plugins proactivity telegram tools".split()
active = {"presence", "configs", "employees", "assignments", "plugins"}
db.executemany("INSERT INTO modules(name,active) VALUES(?,?)", [(name,name in active) for name in all_modules])
db.commit()
`, path.join(root, "apps/configs/migrations/0001_modules.sql"));
}

try {
  await writeFile(config, `GENNIE_DATABASE_PATH=${database}\n`, { mode: 0o600 });
  seed();
  assert.equal((await start()).hash, "");
  await stop();
  sqlite(`
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
for title in ("Conversación de prueba A", "Conversación de prueba B"):
    cur = db.execute("INSERT INTO presence_conversations(title) VALUES(?)", (title,))
    db.execute("INSERT INTO presence_history(conversation_id,speaker,text) VALUES(?, 'user', 'Mensaje ficticio')", (cur.lastrowid,))
db.commit()
`);
  const url = await start();
  assert.equal(url.hash, "");
  const endpoint = new URL("/api/command", url);
  const headers = { "Content-Type": "application/json", Origin: url.origin };
  const command = async (body, requestHeaders = headers) => {
    const response = await fetch(endpoint, { method: "POST", headers: requestHeaders, body: JSON.stringify(body) });
    return { status: response.status, result: await response.json() };
  };
  assert.equal((await command({ action: "snapshot" }, { ...headers, Origin: "http://localhost:32100" })).status, 403);
  assert.equal((await command({ action: "snapshot" }, { "Content-Type": "application/json" })).status, 403);
  assert.equal((await command({ action: "snapshot" }, { ...headers, "Content-Type": "text/plain" })).status, 415);
  assert.equal((await command({ action: "snapshot" })).status, 200);
  assert.equal((await command({ action: "delete_all_chats", confirmed: false })).status, 422);
  assert.equal((await command({ action: "snapshot" })).result.data.conversations.length, 2);
  const source = await command({ action: "plugin_change", change: {
    action: "mcp_save", expected_revision: 0,
    specification: { id: "fixture", name: "Fuente de prueba", connection: { type: "stdio", command: "/usr/bin/false", args: [], env_vars: [] }, timeout_seconds: 2 },
  } });
  assert.equal(source.status, 200, JSON.stringify(source.result));

  browser = await chromium.launch({ headless: true, executablePath: process.env.GENNIE_DASHBOARD_TEST_CHROMIUM });
  const page = await browser.newPage();
  page.setDefaultTimeout(6_000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  // Una credencial antigua de esa pestaña no se envía en el modo local.
  await page.addInitScript(origin => {
    if (location.origin === origin) sessionStorage.setItem("gennie-web-access", "credencial-anterior");
  }, url.origin);
  const firstSnapshot = page.waitForResponse(response =>
    response.url() === endpoint.href && response.request().postDataJSON()?.action === "snapshot");
  await page.goto(url.href);
  assert.equal((await firstSnapshot).request().headers()["x-gennie-access"], undefined);
  await page.getByRole("heading", { name: "Resumen", exact: true }).waitFor();
  assert.equal(new URL(page.url()).hash, "");
  const nav = page.getByRole("navigation", { name: "Navegación principal" });
  const dialog = page.getByRole("dialog");
  const confirm = async label => {
    await page.getByRole("button", { name: label, exact: true }).click();
    await dialog.getByRole("button", { name: "Eliminar", exact: true }).click();
    await dialog.waitFor({ state: "hidden" });
  };

  await nav.getByRole("button", { name: "Empleados" }).click();
  await page.getByRole("button", { name: "Crear empleado" }).click();
  await dialog.getByRole("textbox", { name: "Nombre" }).fill("Empleado temporal");
  await dialog.getByRole("textbox", { name: "Modelo" }).fill("gpt-6-luna");
  await dialog.getByRole("button", { name: "Guardar empleado" }).click();
  await page.getByRole("button", { name: "Editar Empleado temporal" }).click();
  await dialog.getByRole("textbox", { name: "Nombre" }).fill("Empleado actualizado");
  await dialog.getByRole("textbox", { name: "Instrucciones" }).fill("Configuración ficticia");
  await dialog.getByRole("button", { name: "Guardar empleado" }).click();
  await page.getByRole("button", { name: "Editar Empleado actualizado" }).waitFor();
  await confirm("Eliminar empleado");

  await nav.getByRole("button", { name: "Encargos" }).click();
  await page.getByRole("button", { name: "Crear encargo" }).click();
  await dialog.getByRole("textbox", { name: "Título" }).fill("Encargo de prueba");
  await dialog.getByRole("textbox", { name: "Descripción" }).fill("Comprobar cambios del dashboard");
  await dialog.getByRole("button", { name: "Editar datos del plan" }).click();
  const document = dialog.getByRole("textbox", { name: "Datos del plan (JSON)" });
  const plan = JSON.parse(await document.inputValue());
  plan.applications.push({ name: "Notas", kind: "desktop", url: null });
  await document.fill(JSON.stringify(plan));
  await dialog.getByRole("button", { name: "Guardar encargo" }).click();
  const assignment = page.getByRole("button", { name: "Encargo de prueba", exact: true });
  if (process.platform === "darwin") await assignment.locator('[data-slot="source-logo"] img').waitFor();
  await assignment.click();
  if (process.platform === "darwin") await dialog.locator('[data-slot="source-logo"] img').waitFor();
  await dialog.getByRole("button", { name: "Editar encargo" }).click();
  await dialog.getByRole("textbox", { name: "Título" }).fill("Encargo editado");
  await dialog.getByRole("button", { name: "Guardar encargo" }).click();
  await page.getByRole("button", { name: "Encargo editado", exact: true }).click();
  await dialog.getByRole("button", { name: "Eliminar encargo" }).click();
  await page.getByRole("dialog", { name: "Eliminar encargo" }).getByRole("button", { name: "Eliminar", exact: true }).click();
  await page.getByRole("button", { name: "Encargo editado", exact: true }).waitFor({ state: "hidden" });

  await nav.getByRole("button", { name: "Plugins" }).click();
  await page.getByRole("tab", { name: "Fuentes MCP" }).click();
  await page.getByText("Fuente de prueba", { exact: true }).waitFor();
  await page.getByRole("button", { name: "Gestionar", exact: true }).click();
  await dialog.getByRole("heading", { name: "Fuente de prueba" }).waitFor();
  await dialog.getByRole("button", { name: "Guardar permisos" }).click();
  await dialog.waitFor({ state: "hidden" });
  await confirm("Eliminar fuente");
  await page.getByText("Fuente de prueba", { exact: true }).waitFor({ state: "hidden" });

  // Comprueba la fila y su revisión sin tocar el perfil ni el catálogo web personal.
  const logoOrigin = "https://logos.example.invalid";
  const svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect width="20" height="20" fill="teal"/></svg>';
  const fakeLogo = `data:image/svg+xml;base64,${Buffer.from(svg).toString("base64")}`;
  let logoRequests = 0;
  let webPlugin = { revision: 7, manifest: { id: "fixture_web", name: "Plugin web ficticio", origin: `${logoOrigin}/private?fixture=1` } };
  let stale = true;
  const route = "**/api/command";
  const synthetic = async request => {
    const body = request.request().postDataJSON();
    if (body.action === "source_logo") {
      assert.deepEqual(body.source, { kind: "web", url: logoOrigin });
      logoRequests += 1;
      return request.fulfill({ json: { data: fakeLogo } });
    }
    if (body.action === "plugins") return request.fulfill({ json: {
      data: { catalogue_status: "ready", plugins: webPlugin ? [webPlugin] : [], jobs: [], mcp_sources: [] },
    } });
    if (body.action === "plugin_change" && body.change.action === "delete") {
      assert.deepEqual(body.change, { action: "delete", plugin_id: "fixture_web", expected_revision: 7 });
      if (stale) {
        stale = false;
        return request.fulfill({ status: 422, json: { error: "El plugin cambió. Actualiza el catálogo." } });
      }
      webPlugin = null;
      return request.fulfill({ json: { data: { status: "deleted", plugin_id: "fixture_web" } } });
    }
    return request.continue();
  };
  await page.route(route, synthetic);
  await page.getByRole("button", { name: "Actualizar plugins" }).click();
  await page.getByRole("tab", { name: "Web", exact: true }).click();
  const webRow = page.getByRole("button", { name: /Plugin web ficticio/ });
  const thumbnail = webRow.locator('[data-slot="source-logo"] img');
  await thumbnail.waitFor();
  const small = await thumbnail.boundingBox();
  await webRow.click();
  const fullLogo = dialog.locator('[data-slot="source-logo"] img');
  await fullLogo.waitFor();
  const large = await fullLogo.boundingBox();
  assert.ok(small && large && large.width >= small.width * 1.8);
  assert.equal(logoRequests, 1);
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  await page.getByRole("button", { name: "Eliminar plugin", exact: true }).click();
  await dialog.getByRole("button", { name: "Eliminar", exact: true }).click();
  await dialog.getByRole("alert").filter({ hasText: "El plugin cambió" }).waitFor();
  await dialog.getByRole("button", { name: "Eliminar", exact: true }).click();
  await page.getByText("Sin plugins web publicados", { exact: true }).waitFor();
  await page.unroute(route, synthetic);

  await nav.getByRole("button", { name: "Empleados" }).click();
  const beforeProfiles = (await command({ action: "employees" })).result.data.profiles;
  const assistantBefore = beforeProfiles.find(profile => profile.id === "gennie");
  const builderBefore = beforeProfiles.find(profile => profile.id === "plugin_builder");
  await page.getByRole("button", { name: `Editar ${assistantBefore.name}`, exact: true }).click();
  await dialog.getByLabel("Nombre", { exact: true }).fill("Asistente ficticio");
  await dialog.getByLabel("Modelo", { exact: true }).fill("modelo-chat-prueba");
  await dialog.getByRole("combobox", { name: "Esfuerzo" }).click();
  await page.getByRole("option", { name: "Alto", exact: true }).click();
  const avatar = await page.evaluate(() => document.createElement("canvas").toDataURL("image/png").split(",")[1]);
  await dialog.getByLabel("Imagen del asistente").setInputFiles({ name: "prueba.png", mimeType: "image/png", buffer: Buffer.from(avatar, "base64") });
  await dialog.getByRole("button", { name: "Guardar empleado" }).click();
  await page.getByRole("row").filter({ hasText: "Asistente ficticio" }).getByText("modelo-chat-prueba").waitFor();
  const afterProfiles = (await command({ action: "employees" })).result.data.profiles;
  const assistantAfter = afterProfiles.find(profile => profile.id === "gennie");
  assert.equal(assistantAfter.model, "modelo-chat-prueba");
  assert.equal(assistantAfter.effort, "high");
  assert.equal(assistantAfter.revision, assistantBefore.revision + 1);
  assert.deepEqual(afterProfiles.find(profile => profile.id === "plugin_builder"), builderBefore);
  const appearance = (await command({ action: "snapshot" })).result.data;
  assert.ok(appearance.avatar_revision);
  assert.equal((await command({ action: "assistant_avatar", revision: appearance.avatar_revision })).status, 200);

  await nav.getByRole("button", { name: "Ajustes" }).click();
  const settingsTabs = page.getByRole("tablist", { name: "Secciones de ajustes" });
  await settingsTabs.getByRole("tab", { name: "Integraciones" }).click();
  await page.getByText("Zona horaria de Gennie").waitFor();
  assert.equal(await page.getByText("modelo-chat-prueba", { exact: true }).count(), 0);
  await page.getByRole("button", { name: "Editar integraciones" }).click();
  await dialog.getByRole("combobox", { name: "Modo de voz en vivo" }).click();
  await page.getByRole("option", { name: "Dictado y narración local" }).click();
  const telegramToggle = dialog.getByRole("checkbox", { name: "Telegram" });
  const previousTelegram = await telegramToggle.getAttribute("aria-checked");
  await telegramToggle.press("Space");
  assert.notEqual(await telegramToggle.getAttribute("aria-checked"), previousTelegram);
  await telegramToggle.press("Space");
  assert.equal(await telegramToggle.getAttribute("aria-checked"), previousTelegram);
  await dialog.getByRole("button", { name: "Guardar integraciones" }).click();
  await dialog.waitFor({ state: "hidden" });
  assert.equal((await command({ action: "snapshot" })).result.data.general.modes.live, "local");

  // Comprueba los formularios de escritorio y móvil con audio simulado.
  const settingsSnapshot = (await command({ action: "snapshot" })).result.data;
  const audioFixture = async request => {
    const message = request.request().postDataJSON();
    if (message.action === "microphones") return request.fulfill({ json: { data: ["Micrófono de prueba"] } });
    if (message.action !== "snapshot") return request.continue();
    return request.fulfill({ json: { data: {
      ...settingsSnapshot,
      voice_status: "Disabled",
      voice_settings: { provider: "kokoro", enabled: false, voice: "ef_dora", speed_percent: 100, unload_minutes: null,
        inworld_voice: "Ruben", inworld_language: "es", inworld_model: "inworld-tts-2-flash",
        inworld_delivery: "BALANCED", inworld_normalization: "AUTO" },
      dictation_settings: { enabled: true, shortcut: "Ctrl+Option+Space", hold: false, unload_minutes: 10, microphone: null },
    } } });
  };
  await page.route(route, audioFixture);
  assert.equal(await settingsTabs.getByRole("tab").count(), 5);
  assert.equal(await settingsTabs.getByRole("tab", { name: "Asistente", exact: true }).count(), 0);
  await settingsTabs.getByRole("tab", { name: "Narración" }).click();
  const narration = page.getByRole("tabpanel", { name: "Narración" });
  const provider = narration.getByRole("combobox", { name: "Proveedor" });
  await provider.press("ArrowDown");
  await page.getByRole("option", { name: "Inworld remoto" }).click();
  const narrationToggle = narration.getByRole("checkbox", { name: "Habilitar narración" });
  await narrationToggle.press("Space");
  assert.equal(await narrationToggle.getAttribute("aria-checked"), "true");
  await settingsTabs.getByRole("tab", { name: "Dictado" }).click();
  await narration.waitFor({ state: "hidden" });
  await page.setViewportSize({ width: 390, height: 700 });
  const microphone = page.getByRole("combobox", { name: "Micrófono" });
  await microphone.click();
  await page.getByRole("option", { name: "Micrófono de prueba" }).click();
  await microphone.click();
  await page.getByRole("option", { name: "Predeterminado del equipo" }).click();
  assert.equal(await microphone.textContent(), "Predeterminado del equipo");
  await settingsTabs.getByRole("tab", { name: "Narración" }).click();
  assert.equal(await provider.textContent(), "Inworld remoto");
  assert.equal(await narrationToggle.getAttribute("aria-checked"), "true");
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.unroute(route, audioFixture);

  await nav.getByRole("button", { name: "Chats" }).click();
  await page.getByText("Conversación de prueba A", { exact: true }).waitFor();
  await confirm("Eliminar todos los chats");
  await page.getByText("El historial está vacío.", { exact: true }).waitFor();
  await page.reload();
  await nav.getByRole("button", { name: "Chats" }).click();
  await page.getByText("El historial está vacío.", { exact: true }).waitFor();
  // El modo real queda apagado en esta base. Se verifica el recorrido web sin abrir audio.
  assert.equal((await command({ action: "set_live", enabled: true })).status, 422);
  const chatSnapshot = (await command({ action: "snapshot" })).result.data;
  let live = false;
  const liveFixture = async request => {
    const message = request.request().postDataJSON();
    if (message.action !== "snapshot" && message.action !== "set_live") return request.continue();
    if (message.action === "set_live") live = message.enabled;
    return request.fulfill({ json: { data: { ...chatSnapshot, chat_available: true, live_available: true, live_local: false, live_active: live } } });
  };
  await page.route(route, liveFixture);
  await page.getByRole("button", { name: "Iniciar modo en vivo" }).click();
  await dialog.getByRole("heading", { name: "Iniciar Codex Live" }).waitFor();
  await dialog.getByRole("button", { name: "Iniciar voz" }).click();
  await page.getByRole("button", { name: "Finalizar modo en vivo" }).click();
  await page.getByRole("button", { name: "Iniciar modo en vivo" }).waitFor();
  assert.equal(live, false);
  await page.unroute(route, liveFixture);

  await page.setViewportSize({ width: 390, height: 844 });
  await nav.getByRole("button", { name: "Resumen" }).click();
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  assert.deepEqual(errors, []);
  const current = (await command({ action: "snapshot" })).result.data;
  assert.equal(current.conversations.length, 0);
  assert.equal(current.assignments.length, 0);
  assert.equal((await command({ action: "plugins" })).result.data.mcp_sources.length, 0);
  assert.equal((await command({ action: "employees" })).result.data.profiles.some(p => p.name.startsWith("Empleado ")), false);
  await stop();

  const protectedUrl = await start(true);
  const token = new URLSearchParams(protectedUrl.hash.slice(1)).get("access");
  assert.match(token ?? "", /^[a-f0-9]{64}$/);
  const protectedEndpoint = new URL("/api/command", protectedUrl);
  const protectedSnapshot = (extra = {}) => fetch(protectedEndpoint, {
    method: "POST",
    headers: { "Content-Type": "application/json", Origin: protectedUrl.origin, ...extra },
    body: JSON.stringify({ action: "snapshot" }),
  });
  assert.equal((await protectedSnapshot()).status, 403);
  assert.equal((await protectedSnapshot({ "X-Gennie-Access": "incorrecta" })).status, 403);
  assert.equal((await protectedSnapshot({ "X-Gennie-Access": token })).status, 200);

  const protectedPage = await browser.newPage();
  await protectedPage.goto(protectedUrl.href);
  const settingsButton = protectedPage.getByRole("button", { name: "Ajustes", exact: true });
  await settingsButton.click();
  await protectedPage.getByRole("tablist", { name: "Secciones de ajustes" }).waitFor();
  assert.equal(new URL(protectedPage.url()).hash, "");
  await protectedPage.reload();
  await settingsButton.click();
  await protectedPage.getByRole("tablist", { name: "Secciones de ajustes" }).waitFor();
  console.log("OK: acceso local directo, token opcional, empleados, encargos, fuentes MCP, ajustes y chats. Eliminación web y Live con datos simulados.");
} finally {
  try { await browser?.close(); }
  finally {
    try { await stop(); }
    finally { await rm(directory, { recursive: true, force: true }); }
  }
}
