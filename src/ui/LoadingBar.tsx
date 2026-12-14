import { useEffect, useState } from "react";

/** The accent stripe that sweeps along the top edge of what is loading. */
export function LoadingBar() {
  return (
    <div className="pointer-events-none absolute inset-x-0 top-0 h-0.5 overflow-hidden">
      <div className="h-full w-1/3 animate-loading bg-accent motion-reduce:animate-none" />
    </div>
  );
}

/** `on`, once it has stayed on for `ms`; off at once. Quick loads show no loading bar. */
export function useDelayed(on: boolean, ms: number): boolean {
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!on) {
      setLate(false);
      return;
    }
    const timer = setTimeout(() => setLate(true), ms);
    return () => clearTimeout(timer);
  }, [on, ms]);
  return on && late;
}
