/** How the Activity page shows time: days, hours and minutes as each figure needs, or all in minutes or hours. */
export type Show = "auto" | "m" | "h";

/** `hours` as `45 m`, `1 h 30 m` or `2 d 10 h` (no zero part), as `1,234 m`, or as `1.5 h` and `12 h`. */
export function duration(hours: number, show: Show): string {
  const minutes = hours * 60;
  if (show === "h") {
    if (hours > 0 && hours < 0.05) return "<0.1 h";
    return `${(hours < 10 ? +hours.toFixed(1) : Math.round(hours)).toLocaleString("en")} h`;
  }
  if (minutes > 0 && minutes < 0.5) return "<1 m";
  const whole = Math.round(minutes);
  if (show === "m" || whole < 60) return `${whole.toLocaleString("en")} m`;
  const wholeHours = Math.round(whole / 60);
  const [big, small] =
    whole < 24 * 60
      ? [`${Math.floor(whole / 60)} h`, `${whole % 60} m`]
      : [`${Math.floor(wholeHours / 24).toLocaleString("en")} d`, `${wholeHours % 24} h`];
  return small.startsWith("0 ") ? big : `${big} ${small}`;
}
