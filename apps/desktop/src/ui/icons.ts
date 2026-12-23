/** SVG builders for shared interface icons. Each markup is parsed once and cloned after.
 *  The shapes here are Lucide 0.545.0 (ISC license, assets/Lucide-LICENSE.txt): one 2px stroke, round ends and joins. */
const templates = new Map<string, HTMLTemplateElement>();

/** The element `markup` describes, from a cached template. */
export function svg(markup: string): SVGSVGElement {
  let t = templates.get(markup);
  if (!t) {
    t = document.createElement("template");
    t.innerHTML = markup;
    templates.set(markup, t);
  }
  return t.content.firstChild!.cloneNode(true) as SVGSVGElement;
}

export function branchIcon(): SVGSVGElement {
  return svg(`<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="6" x2="6" y1="3" y2="15"></line><circle cx="18" cy="6" r="3"></circle><circle cx="6" cy="18" r="3"></circle><path d="M18 9a9 9 0 0 1-9 9"></path></svg>`);
}

export function plusIcon(): SVGSVGElement {
  return svg(`<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"></path></svg>`);
}

export function chevron(open: boolean): SVGSVGElement {
  return svg(`<svg class="chev${open ? "" : " closed"}" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 9l6 6 6-6"></path></svg>`);
}

export function icon(paths: string): SVGSVGElement {
  return svg(`<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`);
}
