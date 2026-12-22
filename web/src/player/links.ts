const linkOf = new Map<string, string>();

export function linkTarget(ref: string): string {
  return linkOf.get(ref) ?? ref;
}

export function playerKey(ref: string, file: number | null): string {
  return `${linkTarget(ref)}:${file}`;
}

export function rememberLink(ref: string, target: string): void {
  linkOf.set(ref, target);
}
