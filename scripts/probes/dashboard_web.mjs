// Verifica el dashboard con Chromium, una base propia y servicios de audio y proveedor apagados.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { get } from "node:http";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";

const root = path.resolve(import.meta.dirname, "../..");
const authOnly = process.argv.includes("--auth-only");
const binary = path.resolve(process.argv.slice(2).find(value => value !== "--auth-only") ?? path.join(root, "target/debug/gennie"));
const password = "contraseña de prueba Gennie";
const updatedAdminPassword = "nueva contraseña de administrador";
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

function post(url, route, body, extra = {}) {
  return fetch(new URL(route, url), {
    method: "POST", headers: { "Content-Type": "application/json", Origin: url.origin, ...extra },
    body: JSON.stringify(body),
  });
}

function sessionCookie(response) {
  const cookie = response.headers.get("set-cookie");
  assert.match(cookie ?? "", /^gennie_session=[A-Za-z0-9_-]{43}; Path=\/; HttpOnly; SameSite=Strict$/);
  return cookie.split(";")[0];
}

async function signIn(page, credential, username = "admin") {
  await page.getByLabel("Usuario", { exact: true }).fill(username);
  await page.getByLabel("Contraseña", { exact: true }).fill(credential);
  await page.getByRole("button", { name: "Entrar", exact: true }).click();
}

async function verifyAccess(url, page) {
  const command = (action, extra) => post(url, "/api/command", action, extra);
  const snapshot = { action: "snapshot" };
  const login = credentials => post(url, "/api/auth/login", credentials);
  const status = extra => post(url, "/api/auth/session", {}, extra);
  const wrongHost = await new Promise((resolve, reject) => {
    get(url, { headers: { Host: "example.invalid" } }, response => {
      response.resume();
      resolve(response.statusCode);
    }).on("error", reject);
  });
  assert.equal(wrongHost, 421);
  const index = await fetch(url);
  assert.equal(index.status, 200);
  assert.equal(index.headers.get("cache-control"), "no-store");
  const assets = [...(await index.text()).matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)];
  assert.ok(assets.length >= 2);
  for (const [, asset] of assets) assert.equal((await fetch(new URL(asset, url))).status, 200);
  assert.equal((await fetch(new URL("/assets/no-existe.js", url))).status, 401);
  assert.equal((await fetch(new URL("/ruta-futura", url))).status, 401);
  assert.equal((await fetch(new URL("/api/command", url))).status, 401);
  assert.equal((await command(snapshot)).status, 401);
  assert.equal((await command(snapshot, { Origin: "http://localhost:32100" })).status, 403);
  assert.equal((await fetch(new URL("/api/command", url), {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(snapshot),
  })).status, 403);
  assert.equal((await status()).status, 401);
  assert.equal((await post(url, "/api/auth/password", {}, { Origin: "http://localhost:32100" })).status, 403);
  assert.equal((await post(url, "/api/auth/password", {})).status, 401);
  assert.equal((await post(url, "/api/auth/logout", {})).status, 401);

  const firstCredentials = { username: "admin", password: "1234" };
  const restricted = await login(firstCredentials);
  assert.equal(restricted.status, 200);
  assert.deepEqual((await restricted.json()).data, { username: "admin", display_name: null, is_admin: true, must_change_password: true });
  const oldCookie = { Cookie: sessionCookie(restricted) };
  for (const action of ["snapshot", "history", "assistant_avatar", "source_logo", "employees", "plugins", "save_general", "send"]) {
    assert.equal((await command({ action }, oldCookie)).status, 403, action);
  }

  await page.goto(url.href);
  await signIn(page, "incorrecta", "usuario-inexistente");
  await page.getByRole("alert").getByText("El usuario o la contraseña son incorrectos.").waitFor();
  await signIn(page, "1234");
  await page.getByRole("heading", { name: "Cambiar contraseña", exact: true }).waitFor();
  assert.equal(await page.getByRole("navigation").count(), 0);
  assert.equal(await page.getByText(/71 bytes|al menos 12 caracteres/).count(), 0);
  assert.equal((await post(url, "/api/auth/users", {}, oldCookie)).status, 403);
  assert.equal((await post(url, "/api/auth/profile", { username: "otro", display_name: "" }, oldCookie)).status, 403);
  await page.reload();
  await page.getByRole("heading", { name: "Cambiar contraseña", exact: true }).waitFor();
  await page.getByLabel("Contraseña actual", { exact: true }).fill("1234");
  await page.getByLabel("Nueva contraseña", { exact: true }).fill(password);
  await page.getByLabel("Confirmar nueva contraseña", { exact: true }).fill("otra contraseña de prueba");
  await page.getByRole("button", { name: "Cambiar y entrar", exact: true }).click();
  await page.getByRole("alert").getByText("Las contraseñas nuevas deben coincidir.").waitFor();
  await page.getByLabel("Confirmar nueva contraseña", { exact: true }).fill(password);
  await page.getByRole("button", { name: "Cambiar y entrar", exact: true }).click();
  const overview = page.getByRole("heading", { name: "Resumen", exact: true });
  await overview.waitFor();

  assert.equal((await command(snapshot, oldCookie)).status, 401);
  assert.equal((await login(firstCredentials)).status, 401);
  const authenticated = await login({ username: "ADMIN", password });
  const headers = { Cookie: sessionCookie(authenticated) };
  assert.equal((await command(snapshot, { ...headers, "Content-Type": "text/plain" })).status, 415);
  assert.equal((await command(snapshot, headers)).status, 200);
  assert.equal((await command({ action: "delete_all_chats", confirmed: false }, headers)).status, 422);
  assert.equal((await post(url, "/api/auth/logout", {}, headers)).status, 200);
  assert.equal((await command(snapshot, headers)).status, 401);
  const expired = await login({ username: "admin", password });
  const expiredCookie = sessionCookie(expired);
  const expiredHash = createHash("sha256").update(expiredCookie.split("=")[1]).digest("hex");
  sqlite(`
import sqlite3, sys
with sqlite3.connect(sys.argv[1]) as db:
    db.execute("UPDATE auth_sessions SET expires_at='2000-01-01T00:00:00.000Z' WHERE token_hash=?", (bytes.fromhex(sys.argv[2]),))
`, expiredHash);
  assert.equal((await command(snapshot, { Cookie: expiredCookie })).status, 401);
  assert.equal(await page.evaluate(() => document.cookie.includes("gennie_session")), false);

  await page.getByRole("button", { name: "Mi cuenta", exact: true }).click();
  await page.getByRole("heading", { name: "Mi cuenta", exact: true }).waitFor();
  await page.getByRole("button", { name: "Cerrar sesión", exact: true }).click();
  await page.getByRole("heading", { name: "Iniciar sesión", exact: true }).waitFor();
  await page.reload();
  await signIn(page, password);
  await overview.waitFor();

  return async body => {
    const response = await post(url, "/api/command", body, {
      Cookie: (await page.context().cookies(url.href)).map(cookie => `${cookie.name}=${cookie.value}`).join("; "),
    });
    return { status: response.status, result: await response.json() };
  };
}

async function verifyAccounts(url, page) {
  const navigation = page.getByRole("navigation", { name: "Navegación principal" });
  const profile = navigation.getByRole("button", { name: "Mi cuenta", exact: true });
  const users = navigation.getByRole("button", { name: "Usuarios", exact: true });
  await profile.click();
  await page.getByRole("heading", { name: "Mi cuenta", exact: true }).waitFor();
  assert.equal(await profile.getAttribute("aria-current"), "page");
  await page.getByLabel("Usuario", { exact: true }).fill("fernando");
  await page.getByLabel("Nombre visible").fill("Fernando");
  await page.getByRole("button", { name: "Guardar perfil", exact: true }).click();
  await page.getByRole("status").getByText("Perfil actualizado.").waitFor();
  await page.getByRole("button", { name: "Cambiar contraseña", exact: true }).click();
  const security = page.getByRole("dialog", { name: "Cambiar contraseña", exact: true });
  await security.getByLabel("Contraseña actual", { exact: true }).fill(password);
  await security.getByLabel("Nueva contraseña", { exact: true }).fill(updatedAdminPassword);
  await security.getByLabel("Confirmar nueva contraseña", { exact: true }).fill(updatedAdminPassword);
  await security.getByRole("button", { name: "Guardar contraseña", exact: true }).click();
  await security.waitFor({ state: "hidden" });
  await page.getByRole("status").getByText("Contraseña actualizada.").waitFor();
  assert.equal(await profile.getAttribute("aria-current"), "page");
  assert.equal(await page.getByLabel("Usuario", { exact: true }).inputValue(), "fernando");
  await users.click();
  await page.getByRole("heading", { name: "Usuarios", exact: true }).waitFor();
  await page.getByText("Administrador", { exact: true }).waitFor();
  const addUser = page.getByRole("button", { name: "Añadir usuario", exact: true });
  assert.equal(await addUser.evaluate(button => {
    const list = button.closest('[data-slot="card"]');
    const content = list.parentElement;
    const padding = getComputedStyle(content);
    const available = content.clientWidth - parseFloat(padding.paddingLeft) - parseFloat(padding.paddingRight);
    return Math.abs(list.getBoundingClientRect().width - available) <= 1;
  }), true);
  await addUser.click();
  const dialog = page.getByRole("dialog", { name: "Añadir usuario", exact: true });
  const create = dialog.getByRole("button", { name: "Crear usuario", exact: true });
  const temporary = "secreto temporal de prueba";
  await dialog.getByLabel("Usuario", { exact: true }).fill("FERNANDO");
  await dialog.getByLabel("Nombre visible").fill("María");
  await dialog.getByLabel("Contraseña inicial").fill(temporary);
  await create.click();
  await dialog.getByRole("alert").getByText("Ese usuario ya existe.").waitFor();
  await dialog.getByLabel("Usuario", { exact: true }).fill("maria");
  await create.click();
  await dialog.waitFor({ state: "hidden" });
  await page.getByText("María", { exact: true }).waitFor();
  await page.getByText("Contraseña pendiente", { exact: true }).waitFor();

  const member = await browser.newPage();
  try {
    await member.goto(url.href);
    await signIn(member, temporary, "maria");
    await member.getByRole("heading", { name: "Cambiar contraseña", exact: true }).waitFor();
    await member.getByLabel("Contraseña actual", { exact: true }).fill(temporary);
    await member.getByLabel("Nueva contraseña", { exact: true }).fill(password);
    await member.getByLabel("Confirmar nueva contraseña", { exact: true }).fill(password);
    await member.getByRole("button", { name: "Cambiar y entrar", exact: true }).click();
    await member.getByRole("heading", { name: "Resumen", exact: true }).waitFor();
    assert.equal(await member.getByRole("button", { name: "Usuarios", exact: true }).count(), 0);
    const headers = {
      Cookie: (await member.context().cookies(url.href)).map(cookie => `${cookie.name}=${cookie.value}`).join("; "),
    };
    assert.equal((await post(url, "/api/auth/users", {}, headers)).status, 403);
    assert.equal((await post(url, "/api/auth/create-user", { username: "otro", display_name: "", password }, headers)).status, 403);
    assert.equal((await post(url, "/api/auth/profile", { username: "FERNANDO", display_name: "" }, headers)).status, 409);
    await member.getByRole("button", { name: "Mi cuenta", exact: true }).click();
    assert.equal(await member.getByLabel("Nombre visible").inputValue(), "María");
    await member.getByLabel("Nombre visible").fill("María Pérez");
    await member.getByRole("button", { name: "Guardar perfil", exact: true }).click();
    await member.getByRole("status").getByText("Perfil actualizado.").waitFor();
  } finally {
    await member.close();
  }
}

async function verifyOptionalToken() {
  const url = await start(true);
  const token = new URLSearchParams(url.hash.slice(1)).get("access");
  assert.match(token ?? "", /^[a-f0-9]{64}$/);
  const snapshot = { action: "snapshot" };
  assert.equal((await post(url, "/api/command", snapshot)).status, 403);
  assert.equal((await post(url, "/api/command", snapshot, { "X-Gennie-Access": token })).status, 401);
  assert.equal((await post(url, "/api/auth/login", { username: "fernando", password })).status, 403);

  const page = await browser.newPage();
  await page.goto(url.href);
  await signIn(page, updatedAdminPassword, "fernando");
  await page.getByRole("heading", { name: "Resumen", exact: true }).waitFor();
  assert.equal(new URL(page.url()).hash, "");
  await page.reload();
  await page.getByRole("heading", { name: "Resumen", exact: true }).waitFor();
  await page.getByRole("button", { name: "Usuarios", exact: true }).click();
  await page.getByText("María Pérez", { exact: true }).waitFor();
  await page.getByText("Fernando", { exact: true }).waitFor();
  const failedLogin = () => post(url, "/api/auth/login", { username: "fernando", password: "incorrecta" }, { "X-Gennie-Access": token });
  for (let attempt = 0; attempt < 5; attempt++) assert.equal((await failedLogin()).status, 401);
  assert.equal((await failedLogin()).status, 429);
}

async function verifyWorkspace(page, endpoint, command) {
  const source = await command({ action: "plugin_change", change: {
    action: "mcp_save", expected_revision: 0,
    specification: { id: "fixture", name: "Fuente de prueba", connection: { type: "stdio", command: "/usr/bin/false", args: [], env_vars: [] }, timeout_seconds: 2 },
  } });
  assert.equal(source.status, 200, JSON.stringify(source.result));
  const nav = page.getByRole("navigation", { name: "Navegación principal" });
  // Una fuente MCP sin respuesta no debe retener la primera página de mensajes.
  const fixtureScript = path.join(directory, "mcp-wait.mjs");
  const waiting = path.join(directory, "mcp-waiting");
  const release = path.join(directory, "mcp-release");
  await writeFile(fixtureScript, `
import { existsSync, writeFileSync } from "node:fs";
process.stdin.once("data", () => {
  writeFileSync(process.argv[2], "");
  setInterval(() => {
    if (existsSync(process.argv[3])) process.exit(0);
  }, 20);
});
`);
  const slowSource = await command({ action: "plugin_change", change: {
    action: "mcp_save", expected_revision: 0,
    specification: { id: "slow_fixture", name: "Fuente lenta ficticia", timeout_seconds: 6,
      connection: { type: "stdio", command: process.execPath, args: [fixtureScript, waiting, release], env_vars: [] } },
  } });
  assert.equal(slowSource.status, 200);
  let connectionFinished = false;
  const connection = command({ action: "plugin_change", change: {
    action: "mcp_connect", server_id: "slow_fixture", expected_revision: slowSource.result.data.server.revision,
  } }).finally(() => { connectionFinished = true; });
  try {
    const deadline = performance.now() + 2_000;
    while (!existsSync(waiting) && performance.now() < deadline) {
      await new Promise(resolve => setTimeout(resolve, 20));
    }
    assert.ok(existsSync(waiting), "La fuente ficticia debe estar esperando");
    await nav.getByRole("button", { name: "Chats", exact: true }).click();
    const history = page.getByLabel("Historial de mensajes", { exact: true });
    await history.getByText("Mensaje D8", { exact: true }).waitFor({ timeout: 1_500 });
    assert.equal(connectionFinished, false, "El historial debe aparecer antes de liberar la operación");
    await nav.getByRole("button", { name: "Resumen", exact: true }).click();
  } finally {
    await writeFile(release, "");
    await connection;
  }
  const removedSlowSource = await command({ action: "plugin_change", change: {
    action: "mcp_delete", server_id: "slow_fixture", expected_revision: slowSource.result.data.server.revision,
  } });
  assert.equal(removedSlowSource.status, 200);

  const header = page.getByRole("banner");
  const openBrowser = header.getByRole("button", { name: "Abrir Gennie Web", exact: true });
  const newChat = header.getByRole("button", { name: "Nuevo chat", exact: true });
  assert.equal(await openBrowser.count(), 0);
  const browserSnapshot = { ...(await command({ action: "snapshot" })).result.data, browser_available: true };
  const openError = "No se pudo abrir Gennie Web en el equipo de prueba.";
  const startupWarning = "Gennie Web está abierto, pero no se pudo cargar su página de inicio. Puedes recargarla.";
  let openRequests = 0;
  const browserFixture = async request => {
    const body = request.request().postDataJSON();
    if (body.action === "snapshot") return request.fulfill({ json: { data: browserSnapshot } });
    if (body.action !== "open_browser") return request.continue();
    assert.deepEqual(body, { action: "open_browser" });
    openRequests += 1;
    if (openRequests <= 2) {
      browserSnapshot.error = openError;
      return request.fulfill({ status: 422, json: { error: openError } });
    }
    browserSnapshot.error = startupWarning;
    return request.fulfill({ json: { data: browserSnapshot } });
  };
  const route = "**/api/command";
  await page.route(route, browserFixture);
  await nav.getByRole("button", { name: "Ajustes" }).click();
  await openBrowser.waitFor();
  const tooltip = page.getByRole("tooltip").filter({ hasText: "Se abre en el equipo donde corre Gennie." });
  assert.equal(await tooltip.count(), 0);
  await openBrowser.hover();
  await tooltip.waitFor({ state: "attached" });
  await page.keyboard.press("Escape");
  await tooltip.waitFor({ state: "detached" });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.evaluate(() => document.fonts.ready);
  for (const width of [1280, 375, 320]) {
    await page.setViewportSize({ width, height: 800 });
    const button = await openBrowser.boundingBox();
    const chatButton = await newChat.boundingBox();
    const bar = await header.boundingBox();
    assert.ok(button && chatButton && bar && button.x >= bar.x && chatButton.x + chatButton.width <= width,
      `Los botones deben caber en la barra a ${width}px: ${JSON.stringify({ button, chatButton, bar })}`);
    assert.equal(button.height, chatButton.height);
    assert.equal(button.y, chatButton.y);
  }
  await page.emulateMedia({ reducedMotion: null });
  await openBrowser.click();
  const openAlert = page.getByRole("alert").filter({ hasText: openError });
  await openAlert.waitFor();
  await openAlert.getByRole("button", { name: "Cerrar aviso" }).click();
  await openAlert.waitFor({ state: "hidden" });
  await page.waitForResponse(response => response.request().postDataJSON()?.action === "snapshot");
  assert.equal(await openAlert.count(), 0);
  await openBrowser.click();
  await openAlert.waitFor();
  const opened = page.waitForResponse(response =>
    response.url() === endpoint.href && response.request().postDataJSON()?.action === "open_browser");
  await openBrowser.click();
  assert.equal((await opened).status(), 200);
  assert.equal(openRequests, 3);
  const warning = page.getByRole("alert").filter({ hasText: startupWarning });
  await warning.waitFor();
  const warningBox = await warning.boundingBox();
  assert.ok(warningBox && warningBox.x >= 0 && warningBox.x + warningBox.width <= 320);
  assert.equal(await warning.evaluate(element => getComputedStyle(element).position), "fixed");
  await warning.waitFor({ state: "hidden", timeout: 10_000 });
  await page.waitForResponse(response => response.request().postDataJSON()?.action === "snapshot");
  assert.equal(await warning.count(), 0);
  await page.unroute(route, browserFixture);
  await openBrowser.waitFor({ state: "hidden" });
  await page.setViewportSize({ width: 1280, height: 800 });
  const dialog = page.getByRole("dialog");
  const actionsButton = label => page.getByRole("button", { name: `Acciones de ${label}`, exact: true });
  const menu = page.getByRole("menu");
  const menuItem = label => menu.getByRole("menuitem", { name: label, exact: true });
  const pick = async (row, label) => {
    await actionsButton(row).click();
    await menuItem(label).click();
  };
  const confirmDeletion = async () => {
    await dialog.getByRole("button", { name: "Eliminar", exact: true }).click();
    await dialog.waitFor({ state: "hidden" });
  };

  await nav.getByRole("button", { name: "Empleados" }).click();
  await page.getByRole("button", { name: "Crear empleado" }).click();
  await dialog.getByRole("textbox", { name: "Nombre" }).fill("Empleado temporal");
  await dialog.getByRole("textbox", { name: "Modelo" }).fill("gpt-6-luna");
  await dialog.getByRole("button", { name: "Guardar empleado" }).click();
  await page.getByRole("row").filter({ has: actionsButton("Empleado temporal") }).getByText("gpt-6-luna").click();
  await dialog.getByRole("textbox", { name: "Nombre" }).fill("Empleado actualizado");
  await dialog.getByRole("textbox", { name: "Instrucciones" }).fill("Configuración ficticia");
  await dialog.getByRole("button", { name: "Guardar empleado" }).click();
  await pick("Empleado actualizado", "Eliminar empleado");
  await confirmDeletion();

  await nav.getByRole("button", { name: "Encargos" }).click();
  const createAssignment = page.getByRole("button", { name: "Crear encargo" });
  const assignmentSearch = page.getByRole("textbox", { name: "Filtrar encargos" });
  await createAssignment.waitFor();
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 800 });
    const button = await createAssignment.boundingBox();
    const input = await assignmentSearch.boundingBox();
    assert.ok(button && input && input.x + input.width <= button.x && button.x + button.width <= width);
    assert.ok(Math.abs(button.y - input.y) < 2);
  }
  await page.setViewportSize({ width: 1280, height: 800 });
  await createAssignment.click();
  await dialog.getByRole("textbox", { name: "Título" }).fill("Encargo de prueba");
  await dialog.getByRole("textbox", { name: "Descripción" }).fill("Comprobar cambios del dashboard");
  await dialog.getByRole("button", { name: "Editar datos del plan" }).click();
  const document = dialog.getByRole("textbox", { name: "Datos del plan (JSON)" });
  const plan = JSON.parse(await document.inputValue());
  plan.applications.push({ name: "Notas", kind: "desktop", url: null });
  await document.fill(JSON.stringify(plan));
  await dialog.getByRole("button", { name: "Guardar encargo" }).click();
  const assignment = page.getByRole("button", { name: "Encargo de prueba", exact: true });
  const assignmentRow = page.getByRole("row").filter({ has: assignment });
  const executionCell = assignmentRow.getByRole("cell").nth(2);
  if (process.platform === "darwin") await assignment.locator('[data-slot="source-logo"] img').waitFor();
  await assignment.click();
  if (process.platform === "darwin") await dialog.locator('[data-slot="source-logo"] img').waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  await executionCell.click();
  await dialog.getByRole("heading", { name: "Encargo de prueba" }).waitFor();
  await dialog.getByRole("button", { name: "Políticas y propuestas", exact: true }).click();
  await menuItem("Gestionar políticas y propuestas").click();
  await dialog.getByText("Operación", { exact: true }).waitFor();
  await dialog.getByRole("button", { name: "Más acciones", exact: true }).click();
  await menuItem("Eliminar encargo").click();
  await page.getByRole("dialog", { name: "Eliminar encargo" }).getByRole("button", { name: "Cancelar" }).click();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  await executionCell.click({ button: "right" });
  await menuItem("Ver detalles").waitFor();
  await dialog.waitFor({ state: "hidden" });
  await page.keyboard.press("Escape");
  await pick("Encargo de prueba", "Editar encargo");
  await dialog.getByRole("textbox", { name: "Título" }).fill("Encargo editado");
  await dialog.getByRole("button", { name: "Guardar encargo" }).click();
  await page.getByRole("button", { name: "Encargo editado", exact: true }).click({ button: "right" });
  await menuItem("Eliminar encargo").click();
  await page.getByRole("dialog", { name: "Eliminar encargo" }).getByRole("button", { name: "Eliminar", exact: true }).click();
  await page.getByRole("button", { name: "Encargo editado", exact: true }).waitFor({ state: "hidden" });

  await nav.getByRole("button", { name: "Plugins" }).click();
  await page.getByRole("tab", { name: "Fuentes MCP" }).click();
  await page.getByRole("button", { name: /^Fuente de prueba/ }).click();
  await dialog.getByRole("heading", { name: "Fuente de prueba" }).waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  await page.getByText("Fuente de prueba", { exact: true }).click({ button: "right" });
  await menuItem("Gestionar").click();
  await dialog.getByRole("heading", { name: "Fuente de prueba" }).waitFor();
  await dialog.getByRole("button", { name: "Conexión" }).click();
  await menuItem("Editar conexión").waitFor();
  await page.keyboard.press("Escape");
  await dialog.getByRole("heading", { name: "Fuente de prueba" }).waitFor();
  await dialog.getByRole("button", { name: "Guardar permisos" }).click();
  await dialog.waitFor({ state: "hidden" });
  await pick("Fuente de prueba", "Eliminar fuente");
  await confirmDeletion();
  await page.getByText("Fuente de prueba", { exact: true }).waitFor({ state: "hidden" });

  // Comprueba la fila y su revisión sin tocar el perfil ni el catálogo web personal.
  const logoOrigin = "https://logos.example.invalid";
  const svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect width="20" height="20" fill="teal"/></svg>';
  const fakeLogo = `data:image/svg+xml;base64,${Buffer.from(svg).toString("base64")}`;
  let logoRequests = 0;
  let webPlugin = { revision: 7, manifest: { id: "fixture_web", name: "Plugin web ficticio", origin: `${logoOrigin}/private?fixture=1` } };
  let stale = true;
  const synthetic = async request => {
    const body = request.request().postDataJSON();
    if (body.action === "source_logo") {
      assert.deepEqual(body.source, { kind: "web", url: logoOrigin });
      logoRequests += 1;
      return request.fulfill({ json: { data: fakeLogo } });
    }
    if (body.action === "plugins") return request.fulfill({ json: {
      data: { catalogue_status: "ready", plugins: webPlugin ? [webPlugin] : [], jobs: [
        { id: "11", plugin_id: "Construcción en espera", state: "waiting_user" },
        { id: "12", plugin_id: "Construcción cancelada", state: "cancelled" },
      ], mcp_sources: [] },
    } });
    if (body.action === "plugin_change" && body.change.action === "get_job") {
      assert.deepEqual(body.change, { action: "get_job", job_id: 11 });
      return request.fulfill({ json: { data: { state: "waiting_user" } } });
    }
    if (body.action === "plugin_change" && body.change.action === "web_attempts") {
      assert.deepEqual(body.change, { action: "web_attempts", plugin_id: "fixture_web", after: null });
      return request.fulfill({ json: { data: { attempts: [] } } });
    }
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
  const webRow = page.getByRole("button", { name: "Plugin web ficticio Publicado", exact: true });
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
  const webActions = ["Funciones", "Ver intentos", "Editar", "Eliminar plugin"];
  const webMenuButton = actionsButton("Plugin web ficticio");
  await webMenuButton.press("Enter");
  await menu.waitFor();
  assert.deepEqual(await menu.getByRole("menuitem").allTextContents(), webActions);
  await page.keyboard.press("Escape");
  await menu.waitFor({ state: "hidden" });

  await page.waitForFunction(() => document.activeElement?.getAttribute("aria-label") === "Acciones de Plugin web ficticio");

  await pick("Plugin web ficticio", "Ver intentos");
  await dialog.getByRole("heading", { name: "Intentos web" }).waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  await pick("Plugin web ficticio", "Editar");
  await dialog.getByRole("heading", { name: "Editar manifiesto" }).waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });

  await webRow.press("Shift+F10");
  await menuItem("Funciones").press("Enter");
  await dialog.getByRole("button", { name: "Probar función" }).click();
  await menuItem("Preparar función").click();
  await dialog.getByRole("heading", { name: "Preparar función" }).waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });

  await page.setViewportSize({ width: 390, height: 700 });
  await webRow.click({ button: "right" });
  await menu.waitFor();
  assert.deepEqual(await menu.getByRole("menuitem").allTextContents(), webActions);
  const menuBox = await menu.boundingBox();
  assert.ok(menuBox && menuBox.x >= 0 && menuBox.x + menuBox.width <= 390);
  await dialog.waitFor({ state: "hidden" });
  await menuItem("Eliminar plugin").click();
  await dialog.getByRole("button", { name: "Cancelar" }).click();
  await dialog.waitFor({ state: "hidden" });
  await webRow.waitFor();
  await page.setViewportSize({ width: 1280, height: 800 });
  await pick("Plugin web ficticio", "Eliminar plugin");
  await dialog.getByRole("button", { name: "Eliminar", exact: true }).click();
  await dialog.getByRole("alert").filter({ hasText: "El plugin cambió" }).waitFor();
  await dialog.getByRole("button", { name: "Eliminar", exact: true }).click();
  await page.getByText("Sin plugins web publicados", { exact: true }).waitFor();
  await page.getByRole("tab", { name: "Construcciones" }).click();
  const queuedBuild = page.getByRole("row").filter({ has: actionsButton("Construcción en espera") });
  await queuedBuild.getByText("Espera intervención").click();
  await dialog.getByRole("heading", { name: "Construcción en espera" }).waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  await queuedBuild.getByText("Espera intervención").click({ button: "right" });
  await menu.waitFor();
  assert.deepEqual(await menu.getByRole("menuitem").allTextContents(),
    ["Ver trabajo", "Cancelar trabajo", "Continuar", "Abrir acceso web", "Revisar mensaje"]);
  await page.keyboard.press("Escape");
  await actionsButton("Construcción cancelada").click();
  await menu.waitFor();
  assert.deepEqual(await menu.getByRole("menuitem").allTextContents(), ["Ver trabajo", "Revisar mensaje", "Ocultar"]);
  await page.keyboard.press("Escape");
  await page.unroute(route, synthetic);

  await nav.getByRole("button", { name: "Empleados" }).click();
  const beforeProfiles = (await command({ action: "employees" })).result.data.profiles;
  const assistantBefore = beforeProfiles.find(profile => profile.id === "gennie");
  const builderBefore = beforeProfiles.find(profile => profile.id === "plugin_builder");
  const guideBefore = beforeProfiles.find(profile => profile.id === "proactivity_guide");
  await pick(assistantBefore.name, "Editar");
  assert.equal(await dialog.getByRole("combobox", { name: "Proveedor" }).textContent(), "Codex · ChatGPT");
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
  await pick(assistantAfter.name, "Editar");
  await dialog.getByRole("combobox", { name: "Proveedor" }).click();
  assert.deepEqual(await page.getByRole("option").allTextContents(), ["Codex · ChatGPT", "OpenAI directo", "OpenRouter"]);
  await page.getByRole("option", { name: "OpenAI directo", exact: true }).click();
  assert.equal(await dialog.getByLabel("Modelo", { exact: true }).inputValue(), "gpt-6-luna");
  await dialog.getByLabel("Modelo", { exact: true }).fill("gpt-6.2-sol");
  await dialog.getByRole("button", { name: "Guardar empleado" }).click();
  await page.getByRole("row").filter({ hasText: assistantAfter.name }).getByText("OpenAI directo").waitFor();
  await pick(builderBefore.name, "Editar");
  await dialog.getByRole("combobox", { name: "Proveedor" }).click();
  await page.getByRole("option", { name: "OpenRouter", exact: true }).click();
  assert.equal(await dialog.getByLabel("Modelo", { exact: true }).inputValue(), "openai/gpt-5.6-sol");
  await dialog.getByRole("button", { name: "Guardar empleado" }).click();
  await page.getByRole("row").filter({ hasText: builderBefore.name }).getByText("OpenRouter").waitFor();
  const conversationProfiles = (await command({ action: "employees" })).result.data.profiles;
  const assistantApi = conversationProfiles.find(profile => profile.id === assistantBefore.id);
  const builderApi = conversationProfiles.find(profile => profile.id === builderBefore.id);
  assert.equal(assistantApi.provider, "openai_responses");
  assert.equal(assistantApi.model, "gpt-6.2-sol");
  assert.equal(assistantApi.effort, assistantAfter.effort);
  assert.equal(builderApi.provider, "openrouter_responses");
  assert.equal(builderApi.model, "openai/gpt-5.6-sol");
  assert.equal(builderApi.run_commands, builderBefore.run_commands);
  await pick(guideBefore.name, "Editar");
  await dialog.getByRole("combobox", { name: "Proveedor" }).click();
  await page.getByRole("option", { name: "OpenAI directo", exact: true }).click();
  assert.equal(await dialog.getByRole("combobox", { name: "Modelo" }).textContent(), "GPT-6 Luna");
  await dialog.getByLabel("Instrucciones").fill("Distingue las solicitudes de prueba.");
  await dialog.getByRole("button", { name: "Guardar empleado" }).click();
  await page.getByRole("row").filter({ hasText: guideBefore.name }).getByText("OpenAI directo").waitFor();
  const guideAfter = (await command({ action: "employees" })).result.data.profiles.find(profile => profile.id === guideBefore.id);
  assert.equal(guideAfter.provider, "openai_decisions");
  assert.equal(guideAfter.model, "gpt-6-luna");
  assert.equal(guideAfter.instructions, "Distingue las solicitudes de prueba.");
  assert.equal(guideAfter.revision, guideBefore.revision + 1);
  const appearance = (await command({ action: "snapshot" })).result.data;
  assert.ok(appearance.avatar_revision);
  assert.equal((await command({ action: "assistant_avatar", revision: appearance.avatar_revision })).status, 200);

  await nav.getByRole("button", { name: "Ajustes" }).click();
  const settingsTabs = page.getByRole("tablist", { name: "Secciones de ajustes" });
  await settingsTabs.getByRole("tab", { name: "Integraciones" }).click();
  await page.getByText("Zona horaria de Gennie").waitFor();
  assert.equal(await page.getByText("modelo-chat-prueba", { exact: true }).count(), 0);
  await page.getByRole("button", { name: "Editar integraciones" }).click();
  assert.equal(await dialog.getByRole("combobox", { name: "Modo de voz en vivo" }).count(), 0);
  const telegramToggle = dialog.getByRole("checkbox", { name: "Telegram", exact: true });
  const previousTelegram = await telegramToggle.getAttribute("aria-checked");
  await telegramToggle.press("Space");
  assert.notEqual(await telegramToggle.getAttribute("aria-checked"), previousTelegram);
  await telegramToggle.press("Space");
  assert.equal(await telegramToggle.getAttribute("aria-checked"), previousTelegram);
  const telegramLiveToggle = dialog.getByRole("checkbox", { name: "Voz de Telegram", exact: true });
  assert.equal(await telegramLiveToggle.getAttribute("aria-checked"), "false");
  await telegramLiveToggle.press("Space");
  assert.equal(await telegramLiveToggle.getAttribute("aria-checked"), "true");
  await dialog.getByRole("button", { name: "Guardar integraciones" }).click();
  await dialog.waitFor({ state: "hidden" });
  assert.equal((await command({ action: "snapshot" })).result.data.general.modes.live, "codex");

  // Comprueba la narración y las integraciones en tamaños de escritorio y móvil.
  const settingsSnapshot = (await command({ action: "snapshot" })).result.data;
  const audioFixture = async request => {
    const message = request.request().postDataJSON();
    if (message.action !== "snapshot") return request.continue();
    return request.fulfill({ json: { data: {
      ...settingsSnapshot,
      telegram: { ...settingsSnapshot.telegram, id: "bot-ficticio", accounts: [
        { id: "pendiente", name: "Usuario pendiente", access: "pending", profile: null },
        { id: "aprobado", name: "Usuario aprobado", access: "approved", profile: null },
      ] },
      models: [{ kind: "voice", state: "disabled", detail: null }],
      voice_status: "Disabled",
      voice_settings: { provider: "kokoro", enabled: false, voice: "ef_dora", speed_percent: 100, unload_minutes: null,
        inworld_voice: "Ruben", inworld_language: "es", inworld_model: "inworld-tts-2-flash",
        inworld_delivery: "BALANCED", inworld_normalization: "AUTO" },
    } } });
  };
  await page.route(route, audioFixture);
  assert.equal(await settingsTabs.getByRole("tab").count(), 4);
  assert.equal(await settingsTabs.getByRole("tab", { name: "Dictado", exact: true }).count(), 0);
  assert.equal(await settingsTabs.getByRole("tab", { name: "Asistente", exact: true }).count(), 0);
  await settingsTabs.getByRole("tab", { name: "Narración" }).click();
  const narration = page.getByRole("tabpanel", { name: "Narración" });
  const provider = narration.getByRole("combobox", { name: "Proveedor" });
  await provider.press("ArrowDown");
  await page.getByRole("option", { name: "Inworld remoto" }).click();
  const narrationToggle = narration.getByRole("checkbox", { name: "Habilitar narración" });
  await narrationToggle.press("Space");
  assert.equal(await narrationToggle.getAttribute("aria-checked"), "true");
  await settingsTabs.getByRole("tab", { name: "Integraciones" }).click();
  await narration.waitFor({ state: "hidden" });
  await page.setViewportSize({ width: 390, height: 700 });
  assert.equal(await page.getByRole("combobox", { name: "Micrófono" }).count(), 0);
  await settingsTabs.getByRole("tab", { name: "Narración" }).click();
  assert.equal(await provider.textContent(), "Inworld remoto");
  assert.equal(await narrationToggle.getAttribute("aria-checked"), "true");
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  await page.setViewportSize({ width: 1280, height: 800 });
  await settingsTabs.getByRole("tab", { name: "Telegram" }).click();
  await actionsButton("Usuario pendiente").click();
  await menu.waitFor();
  assert.deepEqual(await menu.getByRole("menuitem").allTextContents(), ["Aprobar", "Bloquear"]);
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Bloquear", exact: true }).waitFor();
  await page.getByText("Usuario aprobado", { exact: true }).click({ button: "right" });
  await menu.waitFor();
  assert.deepEqual(await menu.getByRole("menuitem").allTextContents(), ["Bloquear"]);
  await page.keyboard.press("Escape");
  await settingsTabs.getByRole("tab", { name: "Modelos y apariencia" }).click();
  await page.getByRole("button", { name: "Cargar modelo", exact: true }).waitFor();
  await page.getByText("Kokoro", { exact: true }).click({ button: "right" });
  assert.equal(await menuItem("Cargar modelo").getAttribute("aria-disabled"), "true");
  await page.keyboard.press("Escape");
  await page.unroute(route, audioFixture);

  await nav.getByRole("button", { name: "Chats" }).click();
  const chatPanel = page.getByRole("region", { name: "Conversaciones", exact: true });
  const reader = chatPanel.getByLabel("Historial de mensajes", { exact: true });
  const primary = chatPanel.getByRole("button", { name: /^Asistente ficticio/ });
  const alternate = chatPanel.getByRole("button", { name: /^Asistente alterno/ });
  await primary.waitFor();
  await alternate.waitFor();
  await reader.getByText("Mensaje D8", { exact: true }).waitFor();
  const activityButton = page.getByRole("button", { name: "Proactividad", exact: true });
  const activity = page.getByRole("complementary", { name: "Actividad de proactividad" });
  await activityButton.click();
  await activity.getByText("Aún no hay actividad de seguimiento.").waitFor();
  sqlite(`
import json, sqlite3, sys
db = sqlite3.connect(sys.argv[1])
plan = {"follow_up":{"signals":["Cambios en recordatorios"]},"applications":[{"name":"Recordatorios de prueba"}]}
for trigger in ("preparation", "delivery"):
    policy = f"legacy-{trigger}"
    title = "Seguimiento anterior" if trigger == "preparation" else "Entrega ordinaria"
    version = {"chat_follow_up": True, "delivery": {}, "assignment":{"document":{"title":title, **plan}}}
    db.execute("""INSERT INTO assignment_execution_policies(id,assignment_id,instance_id,trigger,revision,enabled,state)
                  VALUES(?,-2,'legacy-test',?,1,0,'paused')""", (policy, trigger))
    db.execute("INSERT INTO assignment_execution_versions VALUES(?,1,?)", (policy, json.dumps(version)))
    db.execute("""INSERT INTO assignment_execution_runs(policy_id,policy_revision,scheduled_at,state)
                  VALUES(?,1,'2026-12-09T13:57:00.000Z',?)""",
               (policy, "running" if trigger == "preparation" else "succeeded"))
db.commit()
`);
  await activity.getByText("Seguimiento anterior · Recordatorios de prueba", { exact: true }).waitFor();
  await activity.getByText("Revisando fuente", { exact: true }).waitFor();
  assert.equal(await activity.getByText("Entrega ordinaria", { exact: false }).count(), 0);
  sqlite(`
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.execute("UPDATE assignment_execution_runs SET state='succeeded',code='reported_success' WHERE policy_id='legacy-preparation'")
db.execute("""INSERT INTO llm_execution_notices(event_key,bot_id,document,state,notice_action,notice_reason,render_attempted_at)
              SELECT 'assignment-execution:' || id,'gennie','{"guidance":{}}','discarded','record','Detalle reservado de prueba',
                     scheduled_at
              FROM assignment_execution_runs WHERE policy_id='legacy-preparation'""")
db.execute("""INSERT INTO llm_execution_notices(event_key,bot_id,document,state,render_attempted_at)
              VALUES('assignment-execution:900','gennie','{"guidance":{}}','discarded','2026-01-01T00:00:00Z')""")
db.commit()
`);
  await activity.getByText("Asistente · Registró la revisión sin avisar", { exact: true }).waitFor();
  const legacyReview = (await command({ action: "proactivity_activity" })).result.data.reviews
    .find(review => review.title === "Seguimiento anterior");
  assert.deepEqual(legacyReview.assessment, {
    state: "discarded", action: "record", guide_state: "not_requested", guide_model: null, failed: false,
  });
  const activityHeader = activity.locator("header");
  await activityHeader.getByText("Total spent $0.00", { exact: true }).waitFor();
  const originalViewport = page.viewportSize();
  for (const viewport of [originalViewport, { width: 320, height: 540 }]) {
    await page.setViewportSize(viewport);
    assert.ok(await activityHeader.getByRole("heading").locator("span").evaluate(title => title.scrollWidth <= title.clientWidth + 1),
      `El título debe caber en una línea a ${viewport.width}px`);
  }
  await page.setViewportSize(originalViewport);
  sqlite(`
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.execute("UPDATE llm_execution_notices SET render_usage=? WHERE notice_action='record'", ('{"input_tokens":110,"output_tokens":20}',))
db.commit()
`);
  // Inserta estados de un encargo ficticio en el diario que consume la ruta HTTP real.
  sqlite(`
import json, sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.execute("""INSERT INTO assignment_execution_policies(id,assignment_id,instance_id,trigger,revision,enabled,state)
              VALUES('activity-fixture',-1,'activity-test','preparation',1,0,'paused')""")
plan = {"source":{"name":"Correo de prueba"}, "share_with_guide":["body","subject"],
        "conditions":[{"kind":"important_message","criteria":"Detectar un correo urgente"}]}
version = {"assignment":{"document":{"title":"Revisar correo", "monitoring":plan}}}
db.execute("INSERT INTO assignment_execution_versions VALUES('activity-fixture',1,?)", (json.dumps(version),))
db.execute("""INSERT INTO assignment_execution_runs(policy_id,policy_revision,scheduled_at,state)
              VALUES('activity-fixture',1,'2026-12-09T14:00:00.000Z','running')""")
db.commit()
`);
  await activity.getByText("Revisando fuente", { exact: true }).waitFor();
  sqlite(`
import json, sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.execute("UPDATE assignment_execution_runs SET state='succeeded',code='observation_recorded' WHERE policy_id='activity-fixture'")
event = db.execute("""INSERT INTO assignment_monitoring_events(policy_id,run_id,instance_id,observation_key,condition_index,identity_key,kind)
                      SELECT policy_id,id,'activity-test','message',0,'id','semantic' FROM assignment_execution_runs WHERE policy_id='activity-fixture'""").lastrowid
report = {"provider":"openrouter","model":"typesafe/jev-1.14","status":"consulting","usage":{}}
db.execute("""INSERT INTO assignment_monitoring_work(event_id,stage,state,context,decision_activity)
              VALUES(?,'evaluation','running',?,?)""", (event, json.dumps({"body":"Mensaje de prueba urgente"}), json.dumps(report)))
db.commit()
`);
  await activity.getByText("Consultando a Jev", { exact: true }).waitFor();
  const criterion = activity.getByText("Detectar un correo urgente", { exact: true });
  assert.equal(await criterion.isVisible(), false);
  const routine = activity.getByRole("checkbox", { name: "Mostrar revisiones sin hallazgos" });
  assert.equal(await activity.getByText("Revisión completada", { exact: true }).count(), 0);
  await routine.check();
  await activity.getByText("Revisión completada", { exact: true }).waitFor();
  await routine.uncheck();
  await activity.locator("summary").filter({ hasText: "Consultando a Jev" }).press("Enter");
  await activity.getByText("Mensaje de prueba urgente", { exact: true }).waitFor();
  await activity.getByText("OpenRouter · typesafe/jev-1.14", { exact: true }).waitFor();
  await activity.getByText("body, subject", { exact: true }).waitFor();
  assert.equal(await criterion.isVisible(), false);
  await activity.getByText("Criterio del encargo", { exact: true }).click();
  await criterion.waitFor();
  await activity.getByText("Criterio del encargo", { exact: true }).click();
  assert.equal(await chatPanel.getByText("Consultando a Jev", { exact: true }).count(), 0);
  await page.setViewportSize({ width: 320, height: 540 });
  const floating = await activity.boundingBox();
  assert.ok(floating && floating.x >= 0 && floating.x + floating.width <= 320 && floating.y + floating.height <= 540);
  assert.ok(await activityHeader.getByRole("heading").locator("span").evaluate(title => title.scrollWidth <= title.clientWidth + 1),
    "El título debe caber a 320px durante una consulta");
  await page.setViewportSize(originalViewport);
  sqlite(`
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.execute("""UPDATE assignment_monitoring_work
              SET state='done',receipt='notify_template',context=NULL,decision_activity=json_set(decision_activity,'$.status','chosen',
                  '$.usage',json('{"input_tokens":100,"output_tokens":0,"cost_estimated":0.0000042}'),'$.input_fields',json('["body"]'))
              WHERE event_id IN (SELECT id FROM assignment_monitoring_events WHERE policy_id='activity-fixture')""")
db.execute("""INSERT INTO assignment_monitoring_notices(event_key,run_id,document,state)
              SELECT 'assignment-local:semantic:' || id,run_id,'{}','discarded'
              FROM assignment_monitoring_events WHERE policy_id='activity-fixture'""")
db.commit()
`);
  await activity.getByText("Decidió avisar en el chat", { exact: true }).waitFor();
  await activity.getByText("Campos de la consulta", { exact: true }).waitFor();
  await activity.getByText("Aviso sin entregar", { exact: true }).waitFor();
  assert.equal(await activity.getByText("body, subject", { exact: true }).count(), 0);
  assert.equal(await criterion.isVisible(), false);
  await activityHeader.getByText("Total spent $0.0000042", { exact: true }).waitFor();
  assert.equal(await activity.getByText(/tokens|parcial/i).count(), 0);
  const { totals } = (await command({ action: "proactivity_activity" })).result.data;
  assert.deepEqual(totals, {
    calls: 3, input_tokens: 210, output_tokens: 20, missing_tokens: 1,
    cost_usd: 0.0000042, missing_cost: 2, estimated_calls: 1,
  });
  assert.equal(await activity.getByText("Mensaje de prueba urgente", { exact: true }).count(), 0);
  assert.equal(await chatPanel.getByText("Decidió avisar en el chat", { exact: true }).count(), 0);
  sqlite(`
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
event, = db.execute("SELECT id FROM assignment_monitoring_events WHERE policy_id='activity-fixture'").fetchone()
db.execute("DELETE FROM assignment_monitoring_notices WHERE event_key=?", (f"assignment-local:semantic:{event}",))
db.execute("UPDATE assignment_monitoring_work SET receipt='escalate' WHERE event_id=?", (event,))
db.execute("INSERT INTO assignment_monitoring_work(event_id,stage,state,receipt) VALUES(?,'delivery','done','escalation_queued')", (event,))
db.execute("""INSERT INTO llm_execution_notices(event_key,bot_id,document,state,notice_action,notice_reason)
              VALUES(?,'gennie','{}','delivered','notify','Se preparó un aviso breve con el plazo confirmado.')""",
           (f"assignment-escalation:{event}",))
db.commit()
`);
  await activity.getByText("Decidió pedir un aviso al Asistente", { exact: true }).waitFor();
  await activity.getByText("Aviso publicado en el chat", { exact: true }).waitFor();
  await activity.getByText("Se preparó un aviso breve con el plazo confirmado.", { exact: true }).waitFor();
  await activity.getByRole("button", { name: "Cerrar proactividad" }).press("Escape");
  await activity.waitFor({ state: "hidden" });
  assert.ok(await activityButton.evaluate(button => button === document.activeElement));
  assert.equal(await reader.getByText("Telegram", { exact: true }).count(), 1);
  assert.equal(await reader.getByText("Mensaje A1", { exact: true }).count(), 0);
  await reader.evaluate(area => { area.scrollTop = 0; });
  await reader.getByText("Mensaje A1", { exact: true }).waitFor();
  assert.ok(await reader.evaluate(area => area.scrollTop > 100), "Se conserva el punto de lectura al anteponer");
  assert.equal(await reader.getByText("Mensaje B1", { exact: true }).count(), 1);
  assert.equal(await reader.getByText("Mensaje del alterno", { exact: true }).count(), 0);
  await alternate.click();
  await reader.getByText("Mensaje del alterno", { exact: true }).waitFor();
  assert.equal(await reader.getByText("Mensaje D8", { exact: true }).count(), 0);

  const chatFixtureState = { ...(await command({ action: "snapshot" })).result.data, chat_available: true };
  const alternateState = chatFixtureState.assistant_chats.find(item => item.id === "asistente_prueba");
  const sent = [];
  const simulatedId = "987654";
  const chatFixture = async request => {
    const body = request.request().postDataJSON();
    if (body.action === "snapshot") return request.fulfill({ json: { data: chatFixtureState } });
    if (body.action === "new_chat") {
      assert.deepEqual(body, { action: "new_chat", assistant: alternateState.id });
      Object.assign(alternateState, { active_id: simulatedId, active_session_empty: true, active_session_started_at: "2026-12-01T20:00:00.000Z" });
      return request.fulfill({ json: { data: chatFixtureState } });
    }
    if (body.action === "send") {
      sent.push(body);
      Object.assign(chatFixtureState, { acknowledgement: chatFixtureState.acknowledgement + 1, acknowledged_text: body.text, reply_assistant_id: body.assistant });
      return request.fulfill({ json: { data: chatFixtureState } });
    }
    return request.continue();
  };
  await page.route(route, chatFixture);
  await newChat.click();
  await reader.getByText("Nueva sesión", { exact: true }).nth(1).waitFor();
  assert.equal(await alternate.count(), 1);
  assert.equal(await reader.getByText("Mensaje del alterno", { exact: true }).count(), 1);
  const composer = chatPanel.getByRole("textbox", { name: "Mensaje", exact: true });
  await composer.fill("Mensaje de la sesión nueva");
  await composer.press("Enter");
  await page.waitForFunction(() => document.querySelector('textarea[aria-label="Mensaje"]')?.value === "");
  assert.deepEqual(sent, [{ action: "send", assistant: alternateState.id, text: "Mensaje de la sesión nueva", quote: null, selected: simulatedId }]);
  await page.unroute(route, chatFixture);

  await primary.click();
  await reader.getByText("Mensaje D8", { exact: true }).waitFor();
  await reader.evaluate(area => { area.scrollTop = 0; });
  await actionsButton("Conversación de prueba A").click();
  await menuItem("Renombrar").click();
  await dialog.getByRole("textbox", { name: "Nombre", exact: true }).fill("Conversación actualizada");
  await dialog.getByRole("button", { name: "Guardar", exact: true }).click();
  await page.getByText("Conversación actualizada", { exact: true }).waitFor();
  assert.equal(await primary.getAttribute("aria-pressed"), "true");
  await pick("Conversación actualizada", "Eliminar chat");
  await confirmDeletion();
  await actionsButton("Conversación de prueba B").waitFor();
  await page.getByRole("button", { name: "Acciones del historial", exact: true }).click();
  await menuItem("Eliminar todo el historial").click();
  await confirmDeletion();
  await page.getByText("El historial está vacío.", { exact: true }).waitFor();
  await page.reload();
  await nav.getByRole("button", { name: "Chats" }).click();
  await page.getByText("El historial está vacío.", { exact: true }).waitFor();
  assert.equal(await page.getByRole("button", { name: "Iniciar modo en vivo" }).count(), 0);
  for (const legacy of [
    { action: "set_live", enabled: true },
    { action: "microphones" },
    { action: "authorize_shortcut" },
    { action: "set_model", model: "dictation", loaded: true },
  ]) {
    assert.equal((await command(legacy)).status, 400);
  }
  const audioSnapshot = (await command({ action: "snapshot" })).result.data;
  assert.equal(audioSnapshot.general.integrations.transcription, true);
  assert.equal(audioSnapshot.general.integrations.live, true);
  assert.equal(audioSnapshot.error, null);
  assert.ok(audioSnapshot.models.every(model => model.kind === "voice"));
  assert.equal(sqlite(`
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
assert db.execute("SELECT enabled,microphone_name FROM transcription_preferences").fetchone() == (1, "Entrada ficticia desconectada")
print("OK")
`).trim(), "OK");

  await page.setViewportSize({ width: 390, height: 844 });
  await nav.getByRole("button", { name: "Resumen" }).click();
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  assert.deepEqual(errors, []);
  const current = (await command({ action: "snapshot" })).result.data;
  assert.equal(current.conversations.length, 0);
  assert.equal(current.assignments.length, 0);
  assert.equal((await command({ action: "plugins" })).result.data.mcp_sources.length, 0);
  assert.equal((await command({ action: "employees" })).result.data.profiles.some(p => p.name.startsWith("Empleado ")), false);
}

try {
  await writeFile(config, `GENNIE_DATABASE_PATH=${database}\n`, { mode: 0o600 });
  seed();
  assert.equal((await start()).hash, "");
  await stop();
  // Recrea una instalación anterior en la base temporal antes de sembrar sus datos.
  sqlite(`
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.executescript("ALTER TABLE auth_users DROP COLUMN display_name; DELETE FROM _soc_migrations_auth WHERE version=2;")
db.execute("UPDATE modules SET active=1 WHERE name IN ('transcription', 'live')")
db.execute("UPDATE transcription_preferences SET enabled=1,microphone_name='Entrada ficticia desconectada'")
db.execute("UPDATE system_modes SET live='local'")
db.execute("""INSERT INTO employees(id,name,role,provider,revision,enabled,model,effort,personality,instructions,read_files,write_files,run_commands,local_actions)
              SELECT 'asistente_prueba','Asistente alterno',role,provider,1,1,model,effort,'','',0,0,0,0 FROM employees WHERE id='gennie'""")
db.execute("INSERT INTO presence_history_scopes(id) VALUES('asistente_prueba')")
for day, letter in enumerate("ABCD", 1):
    date = f"2026-11-{day:02}T12:00:00.000Z"
    cur = db.execute("INSERT INTO presence_conversations(title,created_at,updated_at) VALUES(?,?,?)", (f"Conversación de prueba {letter}", date, date))
    for message in range(1, 9):
        db.execute("INSERT INTO presence_history(conversation_id,speaker,text,created_at) VALUES(?, 'user', ?, ?)",
                   (cur.lastrowid, f"Mensaje {letter}{message}", date))
    if letter == "C":
        db.execute("INSERT INTO presence_channel_conversations(channel_key,conversation_id) VALUES('telegram:ficticio',?)", (cur.lastrowid,))
cur = db.execute("INSERT INTO presence_conversations(title) VALUES('Sesión del otro asistente')")
db.execute("UPDATE presence_assistant_conversations SET assistant_id='asistente_prueba' WHERE conversation_id=?", (cur.lastrowid,))
db.execute("INSERT INTO presence_history(conversation_id,speaker,text) VALUES(?,'user','Mensaje del alterno')", (cur.lastrowid,))
db.commit()
`);
  const url = await start();
  browser = await chromium.launch({ headless: true, executablePath: process.env.GENNIE_DASHBOARD_TEST_CHROMIUM });
  const page = await browser.newPage();
  page.setDefaultTimeout(6_000);
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  const command = await verifyAccess(url, page);
  const migrated = await command({ action: "snapshot" });
  assert.equal(migrated.result.data.conversations.length, 5);
  const previousMessages = sqlite(`
import sqlite3, sys
with sqlite3.connect(sys.argv[1]) as db:
    print("|".join(row[0] for row in db.execute("SELECT text FROM presence_history ORDER BY id")))
`).trim().split("|");
  const expected = ["A", "B", "C", "D"].flatMap(letter =>
    Array.from({ length: 8 }, (_, index) => `Mensaje ${letter}${index + 1}`));
  assert.deepEqual(previousMessages, [...expected, "Mensaje del alterno"]);
  if (!authOnly) await verifyWorkspace(page, new URL("/api/command", url), command);
  await verifyAccounts(url, page);
  assert.deepEqual(errors, []);
  await stop();
  await verifyOptionalToken();
  console.log("OK: autenticación, migración de perfil, creación y permisos de usuarios, cambio obligatorio, reapertura y token adicional.");
  if (!authOnly) console.log("OK: menús por fila, empleados, encargos, fuentes MCP, ajustes y chats.");
} finally {
  try { await browser?.close(); }
  finally {
    try { await stop(); }
    finally { await rm(directory, { recursive: true, force: true }); }
  }
}
