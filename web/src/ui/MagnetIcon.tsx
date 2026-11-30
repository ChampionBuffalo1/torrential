export function MagnetIcon({ className }: { className?: string }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 18 18"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.7}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={`shrink-0 ${className ?? ""}`}
    >
      <path d="M3 3.5h3.5v6a2.5 2.5 0 0 0 5 0v-6H15v6a6 6 0 0 1-12 0z" />
      <path d="M3 6.5h3.5M11.5 6.5H15" />
    </svg>
  );
}
