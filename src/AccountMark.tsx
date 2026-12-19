import { useState, type SyntheticEvent } from "react";
import { classifyLogoImage, getCachedLogoBackdrop, type LogoBackdrop } from "./accountLogoBackdrop";

export function AccountMark({ name, logo }: { name: string; logo?: string | null }) {
  const [failedLogo, setFailedLogo] = useState<string | null>(null);
  const [detected, setDetected] = useState<{ logo: string; backdrop: LogoBackdrop } | null>(null);

  if (logo && logo !== failedLogo) {
    const backdrop: LogoBackdrop = (detected?.logo === logo ? detected.backdrop : undefined)
      ?? getCachedLogoBackdrop(logo)
      ?? "light";
    const handleLoad = (event: SyntheticEvent<HTMLImageElement>) => {
      const next = classifyLogoImage(logo, event.currentTarget);
      setDetected((current) => (current?.logo === logo && current.backdrop === next ? current : { logo, backdrop: next }));
    };
    return (
      <img
        className="account-logo"
        data-backdrop={backdrop}
        src={logo}
        alt=""
        draggable={false}
        onLoad={handleLoad}
        onError={() => setFailedLogo(logo)}
      />
    );
  }
  return <span aria-hidden="true">{name.charAt(0).toUpperCase()}</span>;
}
