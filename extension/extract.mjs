const SKIP_TAGS = new Set(["input", "textarea", "select", "option", "script", "style", "noscript"]);
const SKIP_ROLES = new Set(["textbox", "searchbox", "password", "combobox", "spinbutton", "slider"]);

export function shouldSkip(el) {
  const tag = (el.tagName || "").toLowerCase();
  if (SKIP_TAGS.has(tag)) return true;
  if (el.isContentEditable) return true;
  const role = (el.getAttribute && el.getAttribute("role")) || "";
  if (SKIP_ROLES.has(role.toLowerCase())) return true;
  const type = (el.getAttribute && el.getAttribute("type")) || "";
  if (["password", "email", "tel", "number", "text", "search"].includes(type.toLowerCase())) return true;
  return false;
}

export function extract(doc) {
  const headings = [...doc.querySelectorAll("h1,h2,h3")].map((n) => n.innerText.trim()).filter(Boolean).slice(0, 12);
  const nodes = [];
  const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_ELEMENT);
  while (walker.nextNode()) {
    const el = walker.currentNode;
    if (shouldSkip(el)) continue;
    const text = (el.childNodes && [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent.trim()).join(" ")) || "";
    if (!text) continue;
    nodes.push({
      tag: el.tagName.toLowerCase(),
      role: el.getAttribute("role") || null,
      input_type: el.getAttribute("type") || null,
      content_editable: !!el.isContentEditable,
      text,
    });
  }
  return {
    url: doc.location ? doc.location.href : null,
    title: doc.title || null,
    headings,
    roles: [],
    nodes,
  };
}
