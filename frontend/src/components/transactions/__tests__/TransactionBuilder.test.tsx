import { describe, it, expect, vi } from 'vitest';
import React from 'react';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { TransactionBuilder } from '../TransactionBuilder';

const DESTINATION = `G${'A'.repeat(55)}`;

function buildTransaction(onXdrGenerated = vi.fn()) {
  render(<TransactionBuilder onXdrGenerated={onXdrGenerated} />);
  fireEvent.change(screen.getByPlaceholderText(/destination address/i), {
    target: { value: DESTINATION },
  });
  fireEvent.change(screen.getByPlaceholderText(/^amount$/i), {
    target: { value: '100' },
  });
  fireEvent.click(screen.getByRole('button', { name: /generate xdr/i }));
  return onXdrGenerated;
}

describe('TransactionBuilder XDR preview and signing safety (#3075)', () => {
  it('shows a decoded preview with network, fee and destination before signing', async () => {
    buildTransaction();

    await waitFor(() => {
      expect(screen.getByText('Transaction Preview')).toBeInTheDocument();
    });
    expect(screen.getByText('Test SDF Network ; September 2015')).toBeInTheDocument();
    expect(screen.getByText('100 stroops')).toBeInTheDocument();
    expect(screen.getByText(DESTINATION)).toBeInTheDocument();
  });

  it('rejects an invalid destination without generating XDR', () => {
    render(<TransactionBuilder onXdrGenerated={vi.fn()} />);
    fireEvent.change(screen.getByPlaceholderText(/destination address/i), {
      target: { value: 'GBAD' },
    });
    fireEvent.click(screen.getByRole('button', { name: /generate xdr/i }));

    expect(screen.getByText(/invalid stellar address/i)).toBeInTheDocument();
    expect(screen.queryByText('Transaction Preview')).not.toBeInTheDocument();
  });

  it('requires explicit confirmation before signing', async () => {
    const onXdrGenerated = buildTransaction();

    const sign = await screen.findByRole('button', { name: /confirm & sign/i });
    expect(sign).toBeDisabled();
    fireEvent.click(sign);
    expect(onXdrGenerated).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('checkbox'));
    fireEvent.click(screen.getByRole('button', { name: /confirm & sign/i }));

    await waitFor(() => {
      expect(onXdrGenerated).toHaveBeenCalledTimes(1);
    });
  });

  it('signs exactly the XDR shown in the preview', async () => {
    const onXdrGenerated = buildTransaction();

    await screen.findByText('Transaction Preview');
    const shownXdr = screen.getByText((_, el) => el?.tagName === 'CODE').textContent;

    fireEvent.click(screen.getByRole('checkbox'));
    fireEvent.click(screen.getByRole('button', { name: /confirm & sign/i }));

    await waitFor(() => {
      expect(onXdrGenerated).toHaveBeenCalledWith(shownXdr, 1);
    });
  });
});
