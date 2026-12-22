import { type RefObject, useEffect, useRef, useState } from "react";

/**
 * Tracks whether the element is within `margin` pixels of the window. It stays true once it has been
 * near, so a request made for it is made once. Attach the returned ref to the element.
 */
export function useNear<T extends Element = HTMLDivElement>(margin = 400): [RefObject<T | null>, boolean] {
  const ref = useRef<T>(null);
  const [near, setNear] = useState(false);

  useEffect(() => {
    if (near) return;
    const node = ref.current;
    if (!node) return;
    if (typeof IntersectionObserver === "undefined") {
      setNear(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        setNear(true);
        observer.disconnect();
      },
      { rootMargin: `${margin}px` },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [margin, near]);

  return [ref, near];
}
