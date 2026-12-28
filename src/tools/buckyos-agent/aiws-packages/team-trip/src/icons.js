const planPaths = {
  ChevronUp: 'm6 15 6-6 6 6', ChevronDown: 'm6 9 6 6 6-6', ChevronRight: 'm9 6 6 6-6 6', Check: 'm4 13 5 5L20 6',
  X: 'M6 6l12 12M18 6 6 18', ArrowRight: 'M3 12h18m-7-7 7 7-7 7',
  Utensils: 'M3 3v5a4 4 0 0 0 8 0V3M7 3v18M20 21V3q-5 3-5 11h5',
  ShoppingBag: 'M4 6h16l1 15H3ZM9 9V5a3 3 0 0 1 6 0v4', Flag: 'M5 21V4q4-3 8-1t7 0v10q-4 2-7 0t-8 1',
  BedDouble: 'M3 20V6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14M3 17h18M3 11h18M12 5v6',
  Landmark: 'm12 3 10 5H2zM5 11v7m5-7v7m4-7v7m5-7v7M2 21h20',
  Plane: 'm3 7 10 2 5-5q3-3 4 0 0 1-2 3l-5 5 2 10-3-1-4-7-4 4v3l-4-4h3l4-5-7-3z',
  Bus: 'M3 16V7q0-3 3-3h12q3 0 3 3v9q0 3-3 3H6q-3 0-3-3M3 12h18M6 19v2m12-2v2M7 15h1m8 0h1',
  TrainFront: 'M5 14V6q0-4 7-4t7 4v8q0 4-4 4H9q-4 0-4-4M5 11h14M12 3v8M9 18l-3 4m9-4 3 4M8 14h1m6 0h1',
  Footprints: 'M4 13q-3-7 1-10 5-2 5 6v4zM5 16h5a2.5 2.5 0 0 1-5 0M14 16v-4q0-8 5-6 4 3 1 10zM14 19h5a2.5 2.5 0 0 1-5 0',
  Car: 'M4 10l2-5h12l2 5m-17 0h18v8H3ZM6 14h1m10 0h1M5 18v2m14-2v2',
  Bike: 'M9 16a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0m13 0a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0M5 16l5-8 3 8-6 0m6 0 3-8H8m11 8-4-12h-3',
  Route: 'M7 18h10a3 3 0 0 0 0-6H7a3 3 0 0 1 0-6h10M7 18a2.5 2.5 0 1 0 0 .1M22 6a2.5 2.5 0 1 0 0 .1',
  Map: 'm3 5 6-2 6 2 6-2v16l-6 2-6-2-6 2zm6-2v16m6-14v16',
  MapFilled: 'M2 5 8.5 2l7 3L22 2v17l-6.5 3-7-3L2 22ZM8.5 2v17m7-14v17',
  MapPin: 'M12 22S4 14 4 10a8 8 0 1 1 16 0c0 4-8 12-8 12m3-12a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
  ImagePlus: 'M20 12v8H4V4h8m4 2h6m-3-3v6M4 18l6-6 4 4 2-2 4 4M9 8h.1',
  Plus: 'M12 4v16M4 12h16',
  MessageCircle: 'M4 17a9 9 0 1 1 3 3l-5 2zM8 10h8m-8 4h5',
  FileText: 'M5 2h9l5 5v15H5ZM14 2v6h5M9 12h6m-6 4h4',
  Ellipsis: 'M5 12h.5m6.5 0h.5m6.5 0h.5', List: 'M4 6h.1M8 6h13M4 12h.1M8 12h13M4 18h.1M8 18h13',
  Users: 'M14 8a4 4 0 1 0-8 0 4 4 0 1 0 8 0M2 21v-2q0-4 8-4t8 4v2m0-16a4 4 0 0 1 0 7m2 4q2 1 2 5',
}
function planIcon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('width', '18')
  svg.setAttribute('height', '18')
  svg.setAttribute('aria-hidden', 'true')
  svg.setAttribute('fill', name === 'MapFilled' ? 'currentColor' : 'none')
  svg.setAttribute('stroke', name === 'MapFilled' ? 'white' : 'currentColor')
  svg.setAttribute('stroke-width', name === 'Ellipsis' ? '3' : '1.9')
  svg.setAttribute('stroke-linejoin', 'round')
  svg.setAttribute('stroke-linecap', 'round')
  const path = document.createElementNS(svg.namespaceURI, 'path')
  path.setAttribute('d', planPaths[name])
  svg.append(path)
  return svg
}
