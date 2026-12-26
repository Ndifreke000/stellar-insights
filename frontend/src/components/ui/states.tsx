import React from "react";
import { AlertCircle, Inbox, Loader2, type LucideIcon } from "lucide-react";

/**
 * Shared async-state primitives: use these for every loading / error / empty
 * panel so the app looks the same everywhere and screen readers are told
 * about status changes (role="status" is polite, role="alert" is assertive).
 */

function cx(...classes: Array<string | false | null | undefined>) {
  return classes.filter(Boolean).join(" ");
}

const panel =
  "w-full flex flex-col items-center justify-center gap-4 text-center rounded-3xl glass p-8";

export interface LoadingStateProps {
  /** Visible + announced label. */
  label?: string;
  className?: string;
}

export function LoadingState({ label = "Loading…", className }: LoadingStateProps) {
  return (
    <div role="status" aria-live="polite" className={cx(panel, className)}>
      <Loader2 className="w-10 h-10 text-accent animate-spin" aria-hidden="true" />
      <p className="text-sm font-bold uppercase tracking-widest text-muted-foreground">
        {label}
      </p>
    </div>
  );
}

export interface ErrorStateProps {
  title?: string;
  message?: string | null;
  onRetry?: () => void;
  retryLabel?: string;
  className?: string;
}

export function ErrorState({
  title = "Something went wrong",
  message,
  onRetry,
  retryLabel = "Try again",
  className,
}: ErrorStateProps) {
  return (
    <div role="alert" className={cx(panel, "text-red-400", className)}>
      <AlertCircle className="w-10 h-10" aria-hidden="true" />
      <p className="font-bold uppercase tracking-widest">{title}</p>
      {message ? <p className="text-sm text-muted-foreground">{message}</p> : null}
      {onRetry ? (
        <button
          type="button"
          onClick={onRetry}
          className="px-4 py-2 text-xs font-bold uppercase tracking-widest border border-border/50 rounded-lg text-foreground hover:bg-accent/10"
        >
          {retryLabel}
        </button>
      ) : null}
    </div>
  );
}

export interface EmptyStateProps {
  title: string;
  description?: string;
  icon?: LucideIcon;
  action?: React.ReactNode;
  className?: string;
}

export function EmptyState({
  title,
  description,
  icon: Icon = Inbox,
  action,
  className,
}: EmptyStateProps) {
  return (
    <div role="status" className={cx(panel, className)}>
      <Icon className="w-10 h-10 text-muted-foreground" aria-hidden="true" />
      <p className="font-bold">{title}</p>
      {description ? (
        <p className="text-sm text-muted-foreground max-w-md">{description}</p>
      ) : null}
      {action}
    </div>
  );
}
