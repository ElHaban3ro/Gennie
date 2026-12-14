// Las expresiones para la referencia se quedan fuera de la solicitud al constructor.
const read = (id, url, topic, first, second, mode = 'plain') => ({
  id,
  url,
  origin: new URL(url).origin,
  topic,
  first,
  second,
  mode,
  inputs: [{}, { uppercase: true }],
  objective:
    `Abre ${url} y crea una función de lectura llamada consultar que obtenga en vivo ${topic}. Devuelve {first, second, length} con los dos textos visibles en ese orden, espacios y saltos normalizados a un espacio, y length igual a la suma de sus longitudes JS tras normalizar y transformar. Parámetro opcional uppercase booleano (por defecto false, prueba con {}), si es true convierte ambos a mayúsculas antes de medir. Sin fijar los resultados. Solo lectura pública, sin sesión, envíos, formularios ni cambios.`,
});
// deno-fmt-ignore
export const extended = [
  read("domain", "https://example.org/", "el título principal y el texto del primer párrafo descriptivo, excluye el enlace informativo", "h1", "p:first-of-type"),
  read("nested", "https://the-internet.herokuapp.com/nested_frames", "los textos visibles dentro de los marcos superior central e inferior, respectivamente. Espera su carga, no uses valores fijos", "frame[name=frame-top]||frame[name=frame-middle]||body", "frame[name=frame-bottom]||body", "frames"),
  read("delayed", "https://quotes.toscrape.com/js-delayed/", "la primera cita completa con sus comillas y el nombre del autor de la última cita de la primera página. Espera la carga diferida JavaScript", ".quote:first-of-type .text", ".quote:last-of-type .author"),
  read("novel", "https://httpbin.org/html", "el encabezado de la obra y los primeros 80 caracteres del primer párrafo de la novela después de normalizar espacios", "h1", "p", "excerpt"),
  read("rust_book", "https://doc.rust-lang.org/book/ch01-00-getting-started.html", "el título principal del capítulo sin el número de navegación y el texto del último punto de la lista introductoria del capítulo, excluyendo el índice lateral", "main h1", "main ul li >> nth=-1"),
  read("missing", "https://the-internet.herokuapp.com/status_codes/404", "el texto del primer párrafo de la página de demostración del estado HTTP 404, incluidas todas sus líneas, y el texto visible del enlace de ese párrafo. Es intencional que el servidor devuelva HTTP 404, usa el contenido de la página de demostración si se muestra", "#content p", "#content p a", "expected404"),
  read("ajax_table", "https://datatables.net/examples/data_sources/ajax.html", "el nombre del primer empleado y la oficina (Office) del tercero en la tabla una vez que sus datos Ajax se han cargado. Conserva el orden inicial", "#example tbody tr:nth-child(1) td:nth-child(1)", "#example tbody tr:nth-child(3) td:nth-child(3)", "ajax"),
  read("shadow", "https://the-internet.herokuapp.com/shadowdom", "el encabezado principal y el segundo punto de la lista que muestra el segundo componente Shadow DOM, excluyendo su pie de página", "h1", "my-paragraph ul li:nth-child(2)"),
  read("turtles", "https://www.scrapethissite.com/pages/frames/", "el primer y el último nombre de familia de tortugas de la cuadrícula del catálogo dentro del iframe. No leas el encabezado de portada ni abras detalles", "iframe#iframe||.family-name >> nth=0", "iframe#iframe||.family-name >> nth=-1"),
  read("python_es", "https://docs.python.org/es/3/tutorial/introduction.html", "los títulos de las dos primeras subsecciones numeradas de nivel 2 (h2) del capítulo, incluyendo los números visibles, omitiendo anclas ¶ y menús", "section h2 >> nth=0", "section h2 >> nth=1", "heading"),
  read("pricing", "https://books.toscrape.com/catalogue/category/books/travel_2/index.html", "el título completo y el precio con libra del tercer libro de la categoría. Sigue el enlace a la ficha para obtener el título sin truncar", "article.product_page h1", "article.product_page .product_main .price_color", "detail"),
  read("pages", "https://quotes.toscrape.com/page/2/", "la última cita de la página 2 y la primera cita de la página siguiente, con comillas y sin autores. Sigue el enlace Next para confirmar la página 3", ".quote .text >> nth=-1", ".quote .text >> nth=0", "next"),
  read("embeds", "https://demoqa.com/frames", "el título de sección Frames del documento principal y el texto del encabezado dentro del segundo iframe de la demostración, el marco de tamaño reducido. Omite anuncios", "h1", "iframe#frame2||h1"),
  read("complex_table", "https://www.w3.org/WAI/tutorials/tables/multi-level/", "los textos de los títulos propios (caption) de la primera y segunda tabla de ejemplo de datos, sin encabezados de sección", "table caption >> nth=0", "table caption >> nth=1"),
  read("matrix", "https://en.wikipedia.org/wiki/List_of_countries_by_GDP_(nominal)", "los nombres de los dos primeros países, excluyendo World y territorios agregados, en la primera columna de la tabla principal de PIB nominal. Solo texto del enlace con el nombre, sin notas", "table.wikitable tbody tr td:first-child a:not(.mw-file-description) >> nth=0", "table.wikitable tbody tr td:first-child a:not(.mw-file-description) >> nth=1"),
  read("calendar", "https://www.timeanddate.com/calendar/?year=2024&country=1", "el título principal del calendario con el año y el encabezado del primer apartado Tools con sus textos visibles en el idioma cargado, sin traducir", "h1", "h2 >> nth=0"),
  read("todos", "https://todomvc.com/examples/react/dist/", "el encabezado principal y el primer mensaje de instrucciones del pie de la aplicación, incluso si la lista de tareas está vacía. No crees tareas", "h1", "footer.info p >> nth=0"),
  read("languages", "https://www.wikipedia.org/", "los nombres visibles del primer y décimo idioma, en el orden del DOM del grupo de diez idiomas principales alrededor del globo, sin contar artículos", ".central-featured-lang strong >> nth=0", ".central-featured-lang strong >> nth=9"),
  read("lazy", "https://quotes.toscrape.com/scroll", "la cita en la posición 1 y en la posición 11 con todas sus comillas y sin autor, empezando por 1. Desplázate para cargar el siguiente bloque y asegúrate de que accedes a la misma colección", ".quote .text >> nth=0", ".quote .text >> nth=10", "scroll"),
  read("leaflet", "https://leafletjs.com/examples/quick-start/", "el título de la guía rápida y el título del primer apartado de nivel h3 del artículo, omite la navegación y los controles del mapa", "h2 >> nth=0", "h3 >> nth=0"),
  read("intro", "https://example.org/", "el primer párrafo descriptivo y el texto visible del primer enlace de información del cuerpo, sin traducir", "p >> nth=0", "a >> nth=0"),
];

// El caso domain puede quedar bloqueado si la página carece de encabezado.
export const positive = extended.filter((c) => c.id !== 'domain');
