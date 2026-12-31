import React, { useState } from "react";
import { PlusIcon } from "../../icons/PlusIcon";
import "./addDesignButton.css";

export function AddDesignButton() {
  const [open, setOpen] = useState(false);

  const wrapperRef = React.useRef<HTMLButtonElement>(null);

  React.useEffect(() => {
    if (!open) return;

    function handlePointerDown(e: PointerEvent) {
      if (!wrapperRef.current?.contains(e.target as Node)) setOpen(false);
    }

    document.addEventListener("pointerdown", handlePointerDown);
    return () => document.removeEventListener("pointerdown", handlePointerDown);
  }, [open]);

  return (
    <button
      type="button"
      className={`add-design-btn-wrapper ${open ? "open" : ""}`}
      aria-label="Add design"
      aria-expanded={open}
      onClick={() => setOpen((o) => !o)}
      onPointerEnter={(e) => {
        if (e.pointerType === "mouse") setOpen(true);
      }}
      onPointerLeave={(e) => {
        if (e.pointerType === "mouse") setOpen(false);
      }}
      ref={wrapperRef}
    >
      <span className="popout-blur">
        <span className="popout">
          <span className="add-video add-icon"><p>Video</p></span>
          <span className="add-link add-icon"><p>Link</p></span>
          <span className="add-image add-icon"><p>Image</p></span>
        </span>
        <span className="add-design-btn">
          <PlusIcon />
        </span>
      </span>
    </button>
  );
}
