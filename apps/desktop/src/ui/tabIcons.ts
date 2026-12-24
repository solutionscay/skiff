/**
 * The icons of the view tabs, 24px grid, outline, one 2px stroke in currentColor: the style of the Rune set (runes.ts).
 * tree, tasks, schedules, crew and recorder are from Lucide (https://lucide.dev): list-tree, list-checks,
 * calendar-clock, users and chart-gantt. ISC License, Copyright (c) Lucide Contributors.
 * skippers is Skiff's own: a Skipper's face under its cap.
 */
const S = 'stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"';
const TAB_ICONS = {
  tree: `<path d="M21 12h-8M21 6H8M21 18h-8M3 6v4c0 1.1.9 2 2 2h3M3 10v6c0 1.1.9 2 2 2h3" ${S}/>`,
  skippers: `<path d="M5 10v5a5 5 0 0 0 5 5h4a5 5 0 0 0 5-5v-5M3 10h18M6 10a6 6 0 0 1 12 0M9.5 14v1.5M14.5 14v1.5" ${S}/>`,
  tasks: `<path d="m3 17 2 2 4-4M3 7l2 2 4-4M13 6h8M13 12h8M13 18h8" ${S}/>`,
  schedules: `<path d="M21 7.5V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h3.5M16 2v4M8 2v4M3 10h5M17.5 17.5 16 16.3V14" ${S}/><circle cx="16" cy="16" r="6" ${S}/>`,
  crew: `<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75" ${S}/><circle cx="9" cy="7" r="4" ${S}/>`,
  recorder: `<path d="M10 6h8M12 16h6M3 3v16a2 2 0 0 0 2 2h16M8 11h7" ${S}/>`,
};

/** A tab's icon, 16px at zoom 1. tabs.css sets its size. */
export function tabIcon(name: keyof typeof TAB_ICONS): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", "tab-ico");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.innerHTML = TAB_ICONS[name];
  return svg;
}
