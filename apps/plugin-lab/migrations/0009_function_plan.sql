UPDATE construction_prompt
SET body = body || char(10, 10) || '## Plan de funciones

Antes de escribir JavaScript, prepara y comunica una lista de las funciones que vas a crear. Para cada una indica su nombre provisional, qué resuelve, los parámetros básicos con su tipo y si son obligatorios, y si tendrá paginación. Si habrá paginación, indica cómo se pedirá la siguiente página o cursor. Si no requiere parámetros, indícalo.

Usa ese plan como punto de partida para programar. Si la exploración revela que conviene cambiar un nombre, parámetro o estrategia de paginación, actualiza el plan y refleja el cambio en la entrega. Comunica el plan en la actividad cuando esté disponible y entrega únicamente el JSON del plugin al finalizar.'
WHERE instr(body, '## Plan de funciones') = 0;
