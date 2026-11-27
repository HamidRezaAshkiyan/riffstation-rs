import { useEffect, useId, useRef } from "react";

interface StudioSliderProps {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  defaultValue?: number;
  valueText: string;
  accentColor?: string;
  onChange: (value: number) => void;
  compact?: boolean;
}

export function StudioSlider({
  label,
  value,
  min,
  max,
  step = 0.01,
  defaultValue,
  valueText,
  accentColor = "#10b981",
  onChange,
  compact = false,
}: StudioSliderProps) {
  const id = useId();
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.style.setProperty("--attr-min", String(min));
    el.style.setProperty("--attr-max", String(max));
    el.style.setProperty("--control-value", String(value));
    el.style.setProperty("--slider-fill-color", accentColor);
  }, [min, max, value, accentColor]);

  return (
    <div className={compact ? "space-y-0.5" : "space-y-1"}>
      <div className="flex items-center justify-between text-xs chrome-ui">
        <label htmlFor={id} className="font-medium text-zinc-300">
          {label}
        </label>
        <span className="font-mono text-zinc-200 tabular-nums">{valueText}</span>
      </div>
      <input
        ref={inputRef}
        id={id}
        type="range"
        className="studio-slider"
        min={min}
        max={max}
        step={step}
        value={value}
        aria-valuetext={valueText}
        title={
          defaultValue !== undefined
            ? "Double-click to reset to default"
            : undefined
        }
        onDoubleClick={() => {
          if (defaultValue !== undefined) {
            onChange(defaultValue);
          }
        }}
        onChange={(e) => {
          const v = Number(e.currentTarget.value);
          e.currentTarget.style.setProperty("--control-value", String(v));
          onChange(v);
        }}
      />
    </div>
  );
}
