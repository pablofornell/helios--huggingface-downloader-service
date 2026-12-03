// Where the sun is now, and the path that it takes in the hero.
//
// A simple model: the browser gives the time and the zone, and no location is asked.
//
// 1. The place comes from the name of the time zone, or is guessed from the offset to UTC.
// 2. The date gives the declination of the sun and the equation of time (the common NOAA approximations).
// 3. The moment in UTC and the longitude give the hour angle: 0 at solar noon, 15 degrees per hour.
//
// Step 3 works on UTC, so a change of the clock (DST) moves solar noon on the clock, as it should:
// about 14:15 in summer and 13:15 in winter in Madrid. Good to a few minutes, which is enough for decoration.

export interface Place {
  lat: number;
  lon: number;
}

export interface Sky {
  day: boolean;
  /** Share of the day (sunrise to sunset) or of the night (sunset to sunrise) that has passed, 0 to 1. */
  share: number;
  /** Height of the sun in degrees. Below 0 at night. */
  elevation: number;
}

// The last part of a zone name -> latitude, longitude. Old names of a city are listed too.
const PLACES: Record<string, [number, number]> = {
  Accra: [6, 0], Adelaide: [-35, 139], Algiers: [37, 3], Amsterdam: [52, 5], Anchorage: [61, -150],
  Athens: [38, 24], Auckland: [-37, 175], Baghdad: [33, 44], Bangkok: [14, 100], Beirut: [34, 36],
  Belgrade: [45, 20], Berlin: [53, 13], Bogota: [5, -74], Brisbane: [-27, 153], Brussels: [51, 4],
  Bucharest: [44, 26], Budapest: [47, 19], Buenos_Aires: [-35, -58], Cairo: [30, 31], Calcutta: [23, 88],
  Canary: [28, -15], Caracas: [10, -67], Casablanca: [34, -8], Chicago: [42, -88], Colombo: [7, 80],
  Copenhagen: [56, 13], Darwin: [-12, 131], Denver: [40, -105], Dhaka: [24, 90], Dubai: [25, 55],
  Dublin: [53, -6], Edmonton: [54, -113], Halifax: [45, -64], Helsinki: [60, 25], Ho_Chi_Minh: [11, 107],
  Hobart: [-43, 147], Hong_Kong: [22, 114], Honolulu: [21, -158], Istanbul: [41, 29], Jakarta: [-6, 107],
  Jerusalem: [32, 35], Johannesburg: [-26, 28], Karachi: [25, 67], Kathmandu: [28, 85], Katmandu: [28, 85],
  Kiev: [50, 31], Kolkata: [23, 88], Kyiv: [50, 31], Lagos: [6, 3], Lima: [-12, -77], Lisbon: [39, -9],
  Ljubljana: [46, 15], London: [52, 0], Longyearbyen: [78, 16], Los_Angeles: [34, -118], Luxembourg: [50, 6],
  Madrid: [40, -4], Manila: [15, 121], Melbourne: [-38, 145], Mexico_City: [19, -99], Montevideo: [-35, -56],
  Moscow: [56, 38], Nairobi: [-1, 37], New_York: [41, -74], Oslo: [60, 11], Paris: [49, 2], Perth: [-32, 116],
  Phoenix: [33, -112], Prague: [50, 14], Reykjavik: [64, -22], Riga: [57, 24], Riyadh: [25, 47], Rome: [42, 12],
  Saigon: [11, 107], Santiago: [-33, -71], Sao_Paulo: [-24, -47], Seoul: [38, 127], Shanghai: [31, 121],
  Singapore: [1, 104], Sofia: [43, 23], Stockholm: [59, 18], Sydney: [-34, 151], Taipei: [25, 122],
  Tallinn: [59, 25], Tehran: [36, 51], Tokyo: [36, 140], Toronto: [44, -79], Vancouver: [49, -123],
  Vienna: [48, 16], Vilnius: [55, 25], Warsaw: [52, 21], Winnipeg: [50, -97], Zagreb: [46, 16], Zurich: [47, 9],
};

/** `january` and `july` are the offsets to UTC in minutes, east positive. */
export function placeOf(zone: string, january: number, july: number): Place {
  const known = PLACES[zone.slice(zone.lastIndexOf('/') + 1)];
  if (known) return { lat: known[0], lon: known[1] };
  // The smaller offset is the one without DST. DST in January means the southern half of the Earth.
  return { lat: january > july ? -35 : 40, lon: Math.min(january, july) / 4 };
}

/** The place of this machine. */
export function here(now: Date): Place {
  const offset = (month: number) => -new Date(now.getFullYear(), month, 1).getTimezoneOffset();
  return placeOf(Intl.DateTimeFormat().resolvedOptions().timeZone ?? '', offset(0), offset(6));
}

const RAD = Math.PI / 180;
const sin = (degrees: number) => Math.sin(degrees * RAD);
const cos = (degrees: number) => Math.cos(degrees * RAD);
const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));
const turn = (degrees: number) => ((degrees % 360) + 360) % 360;

/** The edge of the sun touches the horizon here: its size and the bending of light count. */
export const HORIZON = -0.833;

export function skyAt(time: number, place: Place): Sky {
  const lat = clamp(place.lat, -89.9, 89.9);
  const year = new Date(time).getUTCFullYear();
  const days = (time - Date.UTC(year, 0, 1)) / 86_400_000 + 1;
  const declination = -23.44 * cos((360 / 365.25) * (days + 10));
  const b = (360 / 364) * (days - 81);
  const equation = 9.87 * sin(2 * b) - 7.53 * cos(b) - 1.5 * sin(b);
  // -180 to 180, and 0 when the sun is highest.
  const angle = turn(((time / 60_000) % 1440) / 4 + place.lon + equation / 4) - 180;
  const elevation = Math.asin(clamp(sin(lat) * sin(declination) + cos(lat) * cos(declination) * cos(angle), -1, 1)) / RAD;

  // The hour angle of sunset: 180 when the sun never sets, 0 when it never rises.
  const reach = (sin(HORIZON) - sin(lat) * sin(declination)) / (cos(lat) * cos(declination));
  const set = Math.acos(clamp(reach, -1, 1)) / RAD;
  const day = set > 0 && Math.abs(angle) <= set;
  const share = day ? (angle + set) / (2 * set) : turn(angle - set) / (360 - 2 * set);
  return { day, share: clamp(share, 0, 1), elevation };
}

// Height of the sun -> color token. Below the horizon the moon goes from dusk to night.
const DAY: [number, string][] = [[HORIZON, 'rise'], [6, 'low'], [12, 'gold'], [26, 'noon']];
const NIGHT: [number, string][] = [[-12, 'night'], [HORIZON, 'dusk']];

/** The color of the sun or the moon, as a mix of the `--sky-*` tokens, so that it follows the theme. */
export function skyColor(sky: Pick<Sky, 'day' | 'elevation'>, suffix: '' | '-line' = ''): string {
  const stops = sky.day ? DAY : NIGHT;
  const height = clamp(sky.elevation, stops[0]![0], stops.at(-1)![0]);
  const i = Math.max(1, stops.findIndex(([at]) => height <= at));
  const [from, a] = stops[i - 1]!;
  const [to, b] = stops[i]!;
  const part = Math.round(((height - from) / (to - from)) * 1000) / 10;
  return `color-mix(in oklab, var(--sky-${b}${suffix}) ${part}%, var(--sky-${a}${suffix}))`;
}

/** A crescent around the middle, 12 px in radius. */
export const MOON = 'M3.6 -11.4A12 12 0 1 0 11.4 3.6A9.4 9.4 0 0 1 3.6 -11.4Z';

export interface PathPoint {
  x: number;
  y: number;
  /** Direction in radians: 0 is level, more is down. */
  turn: number;
  /** Length from the left end. */
  s: number;
}

// The right half, from the top: an arc of a circle that bends more and more on its way down. The direction
// after the length s is s / radius + bend * (s / half) ^ power, so no piece is straight.
function walk(half: number, fall: number, radius: number, power: number, bend: number): PathPoint[] {
  const points: PathPoint[] = [{ x: 0, y: 0, turn: 0, s: 0 }];
  for (let s = 2; s < 3 * half; s += 2) {
    const last = points.at(-1)!;
    const turn = s / radius + bend * (s / half) ** power;
    if (last.y >= fall || turn > 2.6) break;
    points.push({ x: last.x + 2 * Math.cos(turn), y: last.y + 2 * Math.sin(turn), turn, s });
  }
  return points;
}

/** The path for a hero of this width, from the left to the right end, in pixels from its top left corner. */
export function sunPath(width: number): PathPoint[] {
  const top = 26;
  const wide = width >= 912;
  // Narrow: the sides have no room next to the search box, so the whole path stays above it, only flatter.
  // No real window is that narrow, but it must not break the page.
  const half = wide ? 418 : Math.max(16, width / 2 - 32);
  const fall = wide ? 196 : width < 768 ? Math.min(50, 26 + Math.max(0, width - 400) * 0.08) : 60;
  const radius = Math.max(864, ((half * half) / (2 * fall)) * 1.15);
  const power = wide ? 6.5 : 3;
  // The bend that makes the path just as wide as it should be.
  let low = 0;
  let high = 1;
  for (let i = 0; i < 30; i++) {
    const bend = (low + high) / 2;
    const reach = walk(half, fall, radius, power, bend).reduce((most, p) => Math.max(most, p.x), 0);
    if (reach > half) low = bend;
    else high = bend;
  }
  const right = walk(half, fall, radius, power, high);
  const end = right.at(-1)!.s;
  return [
    ...right.slice(1).reverse().map((p) => ({ x: width / 2 - p.x, y: top + p.y, turn: -p.turn, s: end - p.s })),
    ...right.map((p) => ({ x: width / 2 + p.x, y: top + p.y, turn: p.turn, s: end + p.s })),
  ];
}

/** The point after a length of the path, moved out by some pixels. */
export function pointAt(path: PathPoint[], length: number, out = 0): { x: number; y: number } {
  const s = clamp(length, 0, path.at(-1)!.s);
  const i = Math.max(1, path.findIndex((point) => point.s >= s));
  const p = path[i - 1]!;
  const q = path[i]!;
  const mix = (a: number, b: number) => a + ((b - a) * (s - p.s)) / (q.s - p.s);
  const turn = mix(p.turn, q.turn);
  return { x: mix(p.x, q.x) + out * Math.sin(turn), y: mix(p.y, q.y) - out * Math.cos(turn) };
}
