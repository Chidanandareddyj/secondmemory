const SKIP_TAGS = new Set(["input", "textarea", "select", "option", "script", "style", "noscript"]);
const SKIP_ROLES = new Set(["textbox", "searchbox", "password", "combobox", "spinbutton", "slider"]);

function shouldSkip(el) {
  const tag = (el.tagName || "").toLowerCase();
  if (SKIP_TAGS.has(tag)) return true;
  if (el.isContentEditable) return true;
  const role = (el.getAttribute && el.getAttribute("role")) || "";
  if (SKIP_ROLES.has(role.toLowerCase())) return true;
  const type = (el.getAttribute && el.getAttribute("type")) || "";
  if (["password", "email", "tel", "number", "text", "search"].includes(type.toLowerCase())) return true;
  return false;
}


function eligible(doc) {
  return doc.visibilityState === "visible" && doc.hasFocus() && !!doc.body;
}

function visibleElement(el) {
  if (shouldSkip(el) || el.hidden || el.getAttribute("aria-hidden") === "true") return false;
  return el.checkVisibility({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true });
}

function extract(doc) {
  if (!eligible(doc) || !visibleElement(doc.body)) return null;
  const nodes = [], headings = [];
  // Reject entire hidden/editable branches, including nested heading text.
  const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_ELEMENT, {
    acceptNode: el => visibleElement(el) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT
  });
  let remaining = 50000;
  for (let el = doc.body; el && remaining > 0; el = walker.nextNode()) {
    const text = [...el.childNodes].filter(n => n.nodeType === 3)
      .map(n => n.textContent.trim()).join(" ").trim().slice(0, remaining);
    if (!text) continue;
    remaining -= text.length;
    const tag = el.tagName.toLowerCase();
    if (/^h[123]$/.test(tag) && headings.length < 12) headings.push(text);
    nodes.push({tag, text});
  }
  return {url: doc.location.href, title: doc.title, headings, nodes};
}
