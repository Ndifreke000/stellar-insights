import { NextResponse } from 'next/server';

const DEFAULT_LOCALE = 'en';

export function GET(request: Request) {
  const url = new URL(request.url);
  const locale = url.searchParams.get('locale') || DEFAULT_LOCALE;
  const target = new URL(`/${locale}/settings/gdpr`, url.origin);
  return NextResponse.redirect(target, 308);
}
