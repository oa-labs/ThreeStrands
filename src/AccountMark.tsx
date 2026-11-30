import { useState } from "react";

export function AccountMark({ name, logo }: { name: string; logo?: string | null }) {
  const [failedLogo, setFailedLogo] = useState<string | null>(null);
  if (logo && logo !== failedLogo) {
    return <img className="account-logo" src={logo} alt="" draggable={false} onError={() => setFailedLogo(logo)} />;
  }
  return <span aria-hidden="true">{name.charAt(0).toUpperCase()}</span>;
}
