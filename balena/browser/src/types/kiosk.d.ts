// Shared, global declarations for kiosk pages and tiles. Tiles are classic
// scripts, so nothing here is imported: these types are visible everywhere in src/.

/**
 * Where a tile is drawn on the round screen (see the design system canvas):
 * hero 368x160, pair cell 134x64, cap 220x60, caption one short line near the bottom.
 */
type KioskZone = "hero" | "pair" | "cap" | "caption";

/**
 * window.KIOSK_CONFIG, written at container start by entrypoint.sh from every
 * KIOSK_* balena variable. Values are always strings; a missing key means unset.
 * Read keys with bracket access (config["KIOSK_TUBE_LINES"]) and handle undefined.
 */
type KioskConfig = { readonly [key: `KIOSK_${string}`]: string | undefined };

interface KioskTileContext {
  readonly config: KioskConfig;
  readonly zone: KioskZone;
}

/** What mount() may hand back to the pager. Every member is optional. */
interface KioskTileHandle {
  setVisible?(visible: boolean): void;
  refresh?(): void;
  unmount?(): void;
}

/** The tile contract: tiles/<name>.js sets window.KioskTiles.<name> to one of these. */
interface KioskTile {
  /** Draw into el, fitting el's box. Tiles draw their own cell background. */
  mount(el: HTMLElement, ctx: KioskTileContext): KioskTileHandle | void;
}

/**
 * Registered tiles by name. A tile with extra members (e.g. weather's settings())
 * adds itself here by declaration merging in its own file:
 *   interface KioskTileRegistry { weather?: KioskTile & { settings(c: KioskConfig): ... } }
 */
interface KioskTileRegistry {
  [name: string]: KioskTile | undefined;
}

/**
 * Values tiles announce with window "kiosk:value" events, keyed by name. Add a
 * name by declaration merging in the tile that dispatches it.
 */
interface KioskValueMap {
  "taycan.battery": { value: number | null; charging: boolean };
}

type KioskValueDetail = {
  [K in keyof KioskValueMap]: { name: K } & KioskValueMap[K];
}[keyof KioskValueMap];

interface WindowEventMap {
  "kiosk:value": CustomEvent<KioskValueDetail>;
}

interface Window {
  KIOSK_CONFIG?: KioskConfig;
  KioskTiles?: KioskTileRegistry;
}
