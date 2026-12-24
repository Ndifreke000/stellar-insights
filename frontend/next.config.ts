import type { NextConfig } from "next";
import createNextIntlPlugin from "next-intl/plugin";
import withBundleAnalyzer from "@next/bundle-analyzer";
import withPWA from "@ducanh2912/next-pwa";
import { withSentryConfig } from "@sentry/nextjs/config";

const withNextIntl = createNextIntlPlugin("./src/i18n/request.ts");

const analyzer = withBundleAnalyzer({
  enabled: process.env.ANALYZE === 'true',
});

/**
 * Code splitting strategy (#1136)
 *
 * Heavy chart/analytics components (recharts, framer-motion, NetworkGraph, etc.)
 * are loaded on-demand via Next.js dynamic() in:
 *   src/components/dynamic-imports.ts
 *
 * This keeps them out of the initial JS bundle, reducing Time-to-Interactive.
 * `optimizePackageImports` below enables tree-shaking for the same libraries
 * at the module level as a complementary optimisation.
 *
 * To analyse bundle sizes after a build:
 *   ANALYZE=true npm run build
 */

/**
 * Security headers applied to every route via next.config.ts.
 * The proxy (src/proxy.ts) also sets these at runtime so they are present on
 * both static and dynamic responses.
 *
 * Content-Security-Policy is set only by src/proxy.ts: page responses need a
 * per-request nonce, and browsers enforce every CSP header they receive, so a
 * second static policy here would only add confusion.
 */
const securityHeaders = [
  {
    // HSTS: enforce HTTPS for 2 years across all subdomains and opt into preload list
    key: "Strict-Transport-Security",
    value: "max-age=63072000; includeSubDomains; preload",
  },
  { key: "X-Frame-Options", value: "DENY" },
  { key: "X-Content-Type-Options", value: "nosniff" },
  // OWASP (2025+): the legacy XSS auditor is removed from browsers and could be
  // abused for cross-site leaks; "0" disables it. CSP is the XSS control.
  { key: "X-XSS-Protection", value: "0" },
  { key: "Cross-Origin-Opener-Policy", value: "same-origin" },
  { key: "X-Permitted-Cross-Domain-Policies", value: "none" },
  { key: "Referrer-Policy", value: "strict-origin-when-cross-origin" },
  {
    key: "Permissions-Policy",
    value:
      "camera=(), microphone=(), geolocation=(), payment=(), usb=(), browsing-topics=()",
  },
];

const nextConfig: NextConfig = {
  output: 'standalone',
  compress: true,
  // Never ship readable source to browsers. Sentry still receives hidden
  // source maps at build time and deletes them after upload (see below).
  productionBrowserSourceMaps: false,
  poweredByHeader: false,
  async headers() {
    return [
      {
        source: "/(.*)",
        headers: securityHeaders,
      },
    ];
  },
  experimental: {
    // NOTE: "lucide-react" was removed from this list — Next 16.2.7's
    // barrel-file optimization for it is broken: it corrupts whichever named
    // import happens to be first in a multi-icon `import { A, B, C } from
    // "lucide-react"` statement, regardless of which icon that is (verified
    // by reordering the import and watching the failure follow the first
    // position, not any specific icon name). That turned into hard build
    // failures ("Module has no exported member"), not just a missed
    // optimization, so correctness wins over this bundle-size tweak until
    // upstream fixes it.
    optimizePackageImports: [
      "recharts",
      "framer-motion",
      "@stellar/stellar-sdk",
      "d3-force-3d",
      "react-force-graph-2d",
    ],
  },
  turbopack: {
    root: '../',
  },
  images: {
    formats: ['image/webp', 'image/avif'],
    deviceSizes: [640, 750, 828, 1080, 1200, 1920, 2048, 3840],
    imageSizes: [16, 32, 48, 64, 96, 128, 256, 384],
    minimumCacheTTL: 2592000,
    qualities: [50, 75, 85, 95],
    remotePatterns: [
      {
        protocol: 'https',
        hostname: '**.stellar.org',
      },
    ],
  },
  webpack: (config, { isServer }) => {
    if (!isServer) {
      // Performance budgets — raw sizes (pre-gzip).
      // 500 KB raw ≈ ~200 KB gzipped, matching the documented budget.
      // In CI (process.env.CI=true) violations are errors; locally they are warnings.
      config.performance = {
        hints: process.env.CI ? 'error' : 'warning',
        maxAssetSize: 500 * 1024,       // 500 KB per asset
        maxEntrypointSize: 500 * 1024,  // 500 KB per entrypoint
      };

      config.optimization = {
        ...config.optimization,
        splitChunks: {
          chunks: 'all',
          cacheGroups: {
            default: false,
            vendors: false,
            vendor: {
              filename: 'chunks/vendor.js',
              test: /node_modules/,
              priority: 10,
              reuseExistingChunk: true,
              name: 'vendor',
            },
            charts: {
              filename: 'chunks/charts.js',
              test: /[\\/]node_modules[\\/](recharts|d3-force-3d|react-force-graph-2d)[\\/]/,
              priority: 20,
              reuseExistingChunk: true,
              name: 'charts',
            },
            animation: {
              filename: 'chunks/animation.js',
              test: /[\\/]node_modules[\\/](framer-motion)[\\/]/,
              priority: 20,
              reuseExistingChunk: true,
              name: 'animation',
            },
            common: {
              filename: 'chunks/common.js',
              minChunks: 2,
              priority: 5,
              reuseExistingChunk: true,
              name: 'common',
            },
          },
        },
      };
    }
    return config;
  },
};

const finalConfig = analyzer(withNextIntl(withPWA({
  dest: "public",
  cacheOnFrontEndNav: true,
  aggressiveFrontEndNavCaching: true,
  reloadOnOnline: true,
  disable: process.env.NODE_ENV === "development",
  fallbacks: {
    document: "/offline",
  },
  workboxOptions: {
    disableDevLogs: true,
  },
})(nextConfig)));

export default withSentryConfig(finalConfig, {
  org: process.env.SENTRY_ORG || "payraider",
  project: process.env.SENTRY_PROJECT || "payraider-frontend",
  silent: !process.env.CI,
  widenClientFileUpload: true,
  sourcemaps: { deleteSourcemapsAfterUpload: true },
  bundleSizeOptimizations: { excludeDebugStatements: true },
  webpack: { automaticVercelMonitors: true },
});
