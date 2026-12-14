// Los navegadores informan la ubicación del fallo de sintaxis con formatos distintos.
export function parseJson(text: string, field: string): unknown {
  try {
    return JSON.parse(text)
  } catch (error) {
    const message = error instanceof SyntaxError ? error.message : ""
    const location = /line (\d+) column (\d+)/i.exec(message)
    const at = location ? ` en la línea ${location[1]}, columna ${location[2]}` : ""
    throw new Error(`JSON inválido en ${field}. Revisa las comillas, las comas y los cierres${at}.`)
  }
}
