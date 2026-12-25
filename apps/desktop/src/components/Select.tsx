import { forwardRef, type SelectHTMLAttributes } from "react";

export interface SelectProps extends SelectHTMLAttributes<HTMLSelectElement> {
  wrapperClassName?: string;
}

/**
 * Wraps a native <select> with a themed, non-interactive chevron so hover, press,
 * focus, and native open states animate smoothly without changing browser semantics.
 */
export const Select = forwardRef<HTMLSelectElement, SelectProps>(function Select(
  { className, wrapperClassName, ...props },
  ref,
) {
  const selectClass = className ? `select ${className}` : "select";
  const wrapClass = wrapperClassName ? `select-wrap ${wrapperClassName}` : "select-wrap";
  return (
    <span className={wrapClass}>
      <select ref={ref} className={selectClass} {...props} />
      <svg
        className="select-chevron"
        viewBox="0 0 16 16"
        width="14"
        height="14"
        fill="none"
        aria-hidden="true"
        focusable="false"
      >
        <path
          d="M4.25 6.25L8 10l3.75-3.75"
          stroke="currentColor"
          strokeWidth="1.6"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      </svg>
    </span>
  );
});
