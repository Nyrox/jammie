import { createContext, useContext } from "react";

/** The main content scroll container (virtual lists measure against it). */
export const ScrollContext = createContext<React.RefObject<HTMLDivElement | null> | null>(null);

export function useScrollElement(): () => HTMLDivElement | null {
  const ref = useContext(ScrollContext);
  return () => ref?.current ?? null;
}
