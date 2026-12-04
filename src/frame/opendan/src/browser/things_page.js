// Evaluated in the tab the owner looks at, once it arrives at a page (`browser.things`): the schema.org Product and
// Event nodes of the page's JSON-LD (top level, arrays, @graph, mainEntity; not the entries of a list, which are what
// a listing offers, not what the owner looks at). It reads the document and changes nothing in it.
(() => {
  const KINDS = /^(Product|ProductModel|IndividualProduct|ProductGroup|Event|\w+Event|Festival|Hackathon|CourseInstance)$/;
  const found = [];
  const walk = (node, depth) => {
    if (depth > 6 || !node || typeof node !== 'object') return;
    if (Array.isArray(node)) return node.forEach((one) => walk(one, depth + 1));
    if ([node['@type']].flat().some((type) => KINDS.test(String(type).replace(/^https?:\/\/schema\.org\//, '')))) {
      found.push(node);
      return;
    }
    walk(node['@graph'], depth + 1);
    walk(node.mainEntity, depth + 1);
  };
  for (const script of document.querySelectorAll('script[type="application/ld+json"]')) {
    try {
      walk(JSON.parse(script.textContent), 0);
    } catch (_) {
      // a block that is not JSON says nothing
    }
  }
  const site = document.querySelector('meta[property="og:site_name"]')?.content?.trim() || null;
  return { url: location.href, title: document.title, lang: document.documentElement.lang || null, site_name: site, nodes: found };
})()
