// Los selectores solo sirven al cotejo independiente. El constructor recibe el objetivo.
// deno-fmt-ignore
const rows = [
  ['books','https://books.toscrape.com/','libros del catálogo, título visible del enlace (incluye los puntos suspensivos) y precio con libra','article.product_pod','h3 a','.price_color','title','price','sum'],
  ['countries','https://www.scrapethissite.com/pages/simple/','países, nombre y población','.country','.country-name','.country-population','country','population','sum'],
  ['quotes','https://quotes.toscrape.com/','citas, texto completo con comillas y autor','.quote','.text','.author','quote','author','distinct'],
  ['companies','https://www.w3schools.com/html/html_tables.asp','empresas de la tabla Company / Contact / Country, empresa y país','#customers tr:has(td)','td:nth-child(1)','td:nth-child(3)','company','country','distinct'],
  ['staff','https://datatables.net/examples/basic_init/zero_configuration.html','empleados en el orden inicial de la tabla ya cargada, Name y Salary con formato original','#example tbody tr','td:nth-child(1)','td:nth-child(6)','name','salary','sum'],
  ['tables','https://the-internet.herokuapp.com/tables','filas de Example 2, apellido y deuda Due con símbolo monetario','#table2 tbody tr','td:nth-child(1)','td:nth-child(4)','surname','due','sum'],
  ['hockey','https://www.scrapethissite.com/pages/forms/','equipos de la tabla inicial sin filtros, nombre y victorias (Wins)','tr.team','.name','.wins','team','wins','sum'],
  ['products','https://webscraper.io/test-sites/e-commerce/static/computers/laptops','portátiles del listado, nombre visible del enlace y precio con símbolo monetario','.thumbnail','a.title','.price','model','price','sum'],
  ['async_quotes','https://quotes.toscrape.com/js/','citas tras la carga JavaScript, texto completo con comillas y autor','.quote','.text','.author','quote','author','distinct'],
  ['currency','https://www.ecb.europa.eu/stats/policy_and_exchange_rates/euro_reference_exchange_rates/html/index.en.html','divisas de los tipos de referencia del euro, código de moneda y tasa textual','table.forextable tbody tr:has(.currency)','.currency','.rate','currency','rate','distinct'],
];
// deno-fmt-ignore
const links = [
  ['python','https://docs.python.org/3/tutorial/index.html','capítulos numerados de nivel superior del tutorial, sin subsecciones','.body .toctree-wrapper > ul > li > a'],
  ['django','https://docs.djangoproject.com/en/stable/intro/','enlaces de primer nivel del índice Getting started, excluyendo subsecciones','article .toctree-wrapper > ul > li > a'],
  ['flask','https://flask.palletsprojects.com/en/stable/','temas de primer nivel del índice User’s Guide, excluyendo subsecciones','.body .toctree-wrapper > ul > li > a'],
  ['go','https://go.dev/doc/tutorial/','títulos de tutoriales del listado principal, excluyendo la navegación','main table tr td:first-child a'],
  ['wiki','https://en.wikipedia.org/wiki/List_of_chemical_elements','enlaces de nombres de elementos en la tabla periódica en orden de número atómico, no los símbolos','table.wikitable tbody tr td:nth-of-type(3) > a:first-child'],
  ['git','https://git-scm.com/book/en/v2','títulos de capítulos principales en el índice del libro Pro Git, omite subsecciones','ol.book-toc > li > h2 > a'],
  ['node','https://nodejs.org/api/','temas del índice de módulos de la documentación en el cuerpo principal, excluye navegación global','#apicontent ul:has(> li > a[href$="assert.html"]) > li > a'],
  ['gutenberg','https://www.gutenberg.org/browse/scores/top','títulos completos de los libros del Top 100 EBooks yesterday, con autor y contador si aparecen en el enlace','#books-last1 + ol li a'],
  ['paul','https://www.paulgraham.com/articles.html','títulos de ensayos de la lista principal, sin navegación','tr[valign="top"] > td > img + font > a[href$=".html"]'],
  ['wikipedia_es','https://es.wikipedia.org/wiki/Anexo:Países_por_población','nombres enlazados de países de la tabla principal por población, excluyendo el total mundial','table.wikitable tbody tr td:nth-of-type(2) a:not(.image):not([href*="Archivo"]):not([href*="cite_note"])'],
  ['mozilla','https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Status','enlaces de códigos informativos HTTP, con número y texto (sección Informational responses)','section[aria-labelledby="informational_responses"] dt a'],
  ['playwright','https://playwright.dev/docs/locators','enlaces a métodos recomendados de localización en la primera lista de Quick Guide','article ul:first-of-type > li > a:first-child'],
  ['deno','https://docs.deno.com/runtime/','enlaces con texto de la primera lista de contenido principal de la guía, omite navegación y anclas vacías','main ul:first-of-type li a'],
  ['sitemaps','https://www.sitemaps.org/protocol.html','enlaces del índice de secciones del protocolo en el cuerpo de la página, destinos internos a secciones, omite # sin fragmento','a[href^="#"]:not([href="#"])'],
  ['postgres','https://www.postgresql.org/docs/current/sql-commands.html','sentencias de la lista principal de SQL Commands desde ABORT, sin descripción','div.toc dt a'],
  ['html','https://html.spec.whatwg.org/multipage/','enlaces a capítulos de nivel superior de la tabla de contenidos corta, sin subapartados','ol.brief > li > a'],
  ['pandas','https://pandas.pydata.org/docs/user_guide/index.html','temas de primer nivel en el índice de la guía, sin subsecciones','article .toctree-wrapper > ul > li > a'],
  ['numpy','https://numpy.org/doc/stable/user/','temas de primer nivel en el índice de la guía del usuario, sin subsecciones','article .toctree-wrapper > ul > li > a'],
  ['w3c','https://www.w3.org/TR/WCAG22/','enlaces de nivel superior de la tabla de contenidos, sin subsecciones','nav#toc > ol > li > a'],
  ['curl','https://curl.se/docs/manpage.html','enlaces internos en orden de aparición en todo el manual cuyo destino empieza por #--, con guiones','a[href^="#--"]'],
];
export const cases = [...rows, ...links].map(
  ([id, url, topic, selector, left, right, key = 'label', value = 'url', mode = 'links']) => {
    const fields = mode === 'links'
      ? 'label es el texto visible completo del enlace y url su dirección absoluta resuelta, incluye el fragmento. Descarta enlaces sin texto y duplicados por URL antes de limitar. Agrega internal, número de enlaces seleccionados del mismo origen.'
      : mode === 'sum'
      ? 'Mantén ambos campos como texto visible. Agrega total, suma numérica del segundo campo de las filas seleccionadas, sin símbolos de moneda ni separadores de millares y redondeada a 2 decimales.'
      : 'Mantén ambos campos como texto visible. Agrega distinct, número de valores distintos del segundo campo entre las filas seleccionadas ignorando diferencias de mayúsculas.';
    const objective =
      `En ${url} crea una sola función de lectura con parámetro obligatorio limit entero de 1 a 3 (prueba 3). Extrae en vivo los primeros limit registros en orden de la página actual de ${topic}. Devuelve un objeto con items, arreglo de objetos {${key}, ${value}}, y el agregado en la raíz. ${fields} Normaliza espacios. Solo la página pública indicada, sin sesión, sin interactuar con formularios, sin paginar ni abrir los enlaces. No fijes los valores en el código.`;
    return {
      id,
      url,
      origin: new URL(url).origin,
      topic,
      selector,
      left,
      right,
      key,
      value,
      mode,
      objective,
      inputs: [{ limit: 3 }, { limit: 1 }],
    };
  },
);

// Requiere dos delegaciones independientes y recorridos por más de una vista.
export const catalog = {
  id: 'catalog',
  origin: 'https://books.toscrape.com',
  url: 'https://books.toscrape.com/catalogue/page-2.html',
  objective:
    `En https://books.toscrape.com/catalogue/page-2.html crea un plugin de solo lectura con exactamente dos funciones independientes para la página 2 del catálogo. Ambas reciben position, entero obligatorio de 1 a 3 (prueba 2), contando desde 1. La función ficha abre el detalle del libro en esa posición y devuelve {title, upc, stock}, título completo de la ficha, código UPC como texto y unidades disponibles como número. La función comparar compara ese libro con el de igual posición de la página siguiente siguiendo el enlace de avance y devuelve {current, next, difference}, precios numéricos de la página 2 y 3 y diferencia firmada next menos current en libras redondeada a dos decimales. Lee los datos en vivo, comprueba las vistas, no fijes resultados en el código. No inicies sesión ni uses carrito ni formularios.`,
  inputs: [{ position: 2 }, { position: 1 }, { position: 3 }],
};
