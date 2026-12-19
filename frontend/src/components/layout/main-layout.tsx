"use client";

import React, { useState } from "react";
import { Header } from "./header";
import { Sidebar } from "./sidebar";
import { BottomNav } from "./bottom-nav";
import { SkipNavigation } from "../SkipNavigation";

interface LayoutProps {
  children: React.ReactNode;
}

interface ErrorBoundaryState {
  hasError: boolean;
}

class LayoutErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  state: ErrorBoundaryState = { hasError: false };

  static getDerivedStateFromError(): ErrorBoundaryState {
    return { hasError: true };
  }

  componentDidCatch(error: Error, errorInfo: React.ErrorInfo) {
    if (typeof window !== "undefined") {
      import("@sentry/nextjs")
        .then((Sentry) => {
          Sentry.captureException(error, {
            extra: { componentStack: errorInfo.componentStack },
          });
        })
        .catch(() => {
          // Sentry is optional; avoid masking the original error.
        });
    }
  }

  handleReset = () => {
    this.setState({ hasError: false });
  };

  render() {
    if (this.state.hasError) {
      return (
        <div
          role="alert"
          className="flex min-h-[50vh] flex-col items-center justify-center gap-4 p-8 text-center"
        >
          <h2 className="text-lg font-semibold text-gray-900 dark:text-gray-100">
            Something went wrong
          </h2>
          <p className="max-w-md text-sm text-gray-600 dark:text-gray-400">
            This section failed to render. You can try again without reloading
            the whole page.
          </p>
          <button
            type="button"
            onClick={this.handleReset}
            className="rounded-md bg-blue-600 px-4 py-2 text-sm font-medium text-white hover:bg-blue-700 focus:outline-none focus:ring-2 focus:ring-blue-500 focus:ring-offset-2"
          >
            Try again
          </button>
        </div>
      );
    }

    return this.props.children;
  }
}

export function MainLayout({ children }: LayoutProps) {
  const [sidebarOpen, setSidebarOpen] = useState(false);

  const handleMenuToggle = () => {
    setSidebarOpen(!sidebarOpen);
  };

  const handleSidebarClose = () => {
    setSidebarOpen(false);
  };

  return (
    <>
      {/* Skip Navigation Links */}
      <SkipNavigation />

      <div className="min-h-screen bg-gray-50 dark:bg-slate-950">
        <Header onMenuToggle={handleMenuToggle} sidebarOpen={sidebarOpen} />
        <Sidebar open={sidebarOpen} onClose={handleSidebarClose} />

        {/* Main Content with proper landmark */}
        <main 
          id="main-content" 
          className="pt-16 lg:pl-64 pb-16 lg:pb-0"
          role="main"
          aria-label="Main content"
        >
          <div className="min-h-[calc(100vh-128px)] lg:min-h-[calc(100vh-64px)]">
            <LayoutErrorBoundary>{children}</LayoutErrorBoundary>
          </div>
        </main>

        {/* Bottom Navigation for Mobile */}
        <BottomNav />
      </div>
    </>
  );
}
