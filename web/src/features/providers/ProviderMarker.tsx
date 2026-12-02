import type { CSSProperties } from "react";

export function ProviderMarker({ color }: { color: string }) {
  const style = { "--provider-color": color } as CSSProperties;
  return (
    <span
      aria-hidden="true"
      data-testid="provider-marker"
      className="inline-block size-3 rounded-full bg-(--provider-color)"
      style={style}
    />
  );
}
