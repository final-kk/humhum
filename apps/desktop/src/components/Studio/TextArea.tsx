import {
  forwardRef,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  type TextareaHTMLAttributes,
} from "react";

export interface TextAreaProps extends TextareaHTMLAttributes<HTMLTextAreaElement> {
  variant?: "boxed" | "borderless";
  autoGrow?: boolean;
  maxRowsHeight?: number;
}

export const TextArea = forwardRef<HTMLTextAreaElement, TextAreaProps>(function TextArea(
  {
    variant = "boxed",
    autoGrow = false,
    maxRowsHeight = 150,
    className,
    value,
    style,
    ...props
  },
  forwardedRef
) {
  const innerRef = useRef<HTMLTextAreaElement>(null);
  useImperativeHandle(forwardedRef, () => innerRef.current!);

  useLayoutEffect(() => {
    const el = innerRef.current;
    if (!el || !autoGrow) return;
    el.style.height = "auto";
    const nextHeight = Math.min(el.scrollHeight, maxRowsHeight);
    el.style.height = `${nextHeight}px`;
    el.style.overflowY = el.scrollHeight > maxRowsHeight ? "auto" : "hidden";
  }, [autoGrow, maxRowsHeight, value]);

  const variantClass = variant === "borderless" ? "textarea-borderless" : "textarea-box";
  const mergedClass = className ? `${variantClass} ${className}` : variantClass;
  const mergedStyle = autoGrow ? { ...style, maxHeight: maxRowsHeight } : style;

  return <textarea ref={innerRef} className={mergedClass} value={value} style={mergedStyle} {...props} />;
});
