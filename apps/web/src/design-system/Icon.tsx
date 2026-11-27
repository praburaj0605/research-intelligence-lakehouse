/** "Facet" icons, drawn from scratch for this product (mockups/shared/icons.js): 24-unit grid,
 *  straight segments only, square caps, mitred joins. Stroke weight comes from --icon-stroke. */
const PATHS = {
  projects: "M3 7 H9 L11 9 H21 V20 H3 Z M3 12 H21",
  search: "M7.8 4.5 H13.2 L17 8.3 V12.7 L13.2 16.5 H7.8 L4 12.7 V8.3 Z M15.8 15.8 L21 21",
  audit: "M12 3 L20 6 V12 L12 21 L4 12 V6 Z M8.5 12 L11 14.5 L15.5 9.5",
  settings: "M4 6 H20 M4 12 H20 M4 18 H20 M9 3.5 V8.5 M15 9.5 V14.5 M7 15.5 V20.5",
  members: "M9 4 L12 7 L9 10 L6 7 Z M3 20 V16 L6 13 H12 L15 16 V20 M16 5 L18.5 7.5 L16 10 M17 13 H19 L21.5 15.5 V20",
  plus: "M12 5 V19 M5 12 H19",
  sun: "M9 7 H15 L17 9 V15 L15 17 H9 L7 15 V9 Z M12 2 V4 M12 20 V22 M2 12 H4 M20 12 H22 M4.9 4.9 L6.3 6.3 M17.7 17.7 L19.1 19.1 M4.9 19.1 L6.3 17.7 M17.7 6.3 L19.1 4.9",
  moon: "M14 3 L9 5 L6 9 V15 L9 19 L14 21 L19 19 L21 16 L16 15 L13 12 L12 8 Z",
} as const;

export type IconName = keyof typeof PATHS;

export function Icon({ name }: { name: IconName }) {
  return (
    <svg className="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeLinecap="square" strokeLinejoin="miter" aria-hidden="true" focusable="false">
      <path d={PATHS[name]} />
    </svg>
  );
}
