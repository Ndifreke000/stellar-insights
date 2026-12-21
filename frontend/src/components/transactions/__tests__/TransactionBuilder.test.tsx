import React from 'react';
import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { TransactionBuilder } from '../TransactionBuilder';

jest.mock('@stellar/stellar-sdk', () => {
  const actual = jest.requireActual('@stellar/stellar-sdk');
  return {
    ...actual,
    TransactionBuilder: jest.fn().mockImplementation(() => ({
      addOperation: jest.fn().mockReturnThis(),
      setTimeout: jest.fn().mockReturnThis(),
      build: jest.fn().mockReturnValue({
        toXDR: jest.fn().mockReturnValue('AAAAAgAAAABmockXDR'),
        operations: [
          {
            type: 'payment',
            destination: 'GDESTINATION123',
            amount: '100.0000000',
            asset: { code: 'XLM', issuer: undefined },
          },
        ],
        fee: '100',
        networkPassphrase: 'Test SDF Network ; September 2015',
      }),
    })),
  };
});

describe('TransactionBuilder XDR preview and signing safety', () => {
  const defaultProps = {
    sourceAccount: 'GSOURCE123',
    network: 'testnet' as const,
    onSign: jest.fn(),
  };

  beforeEach(() => {
    jest.clearAllMocks();
  });

  it('shows a decoded preview before signing', async () => {
    render(<TransactionBuilder {...defaultProps} />);

    fireEvent.change(screen.getByLabelText(/destination/i), {
      target: { value: 'GDESTINATION123' },
    });
    fireEvent.change(screen.getByLabelText(/amount/i), {
      target: { value: '100' },
    });
    fireEvent.click(screen.getByRole('button', { name: /build/i }));

    await waitFor(() => {
      expect(screen.getByText(/preview/i)).toBeInTheDocument();
    });

    expect(screen.getByText(/GDESTINATION123/)).toBeInTheDocument();
    expect(screen.getByText(/100/)).toBeInTheDocument();
    expect(screen.getByText(/testnet/i)).toBeInTheDocument();
  });

  it('highlights network, fee, and destination in the preview', async () => {
    render(<TransactionBuilder {...defaultProps} />);

    fireEvent.change(screen.getByLabelText(/destination/i), {
      target: { value: 'GDESTINATION123' },
    });
    fireEvent.change(screen.getByLabelText(/amount/i), {
      target: { value: '100' },
    });
    fireEvent.click(screen.getByRole('button', { name: /build/i }));

    await waitFor(() => {
      expect(screen.getByTestId('preview-network')).toHaveTextContent(/testnet/i);
      expect(screen.getByTestId('preview-fee')).toHaveTextContent(/100/);
      expect(screen.getByTestId('preview-destination')).toHaveTextContent(
        /GDESTINATION123/,
      );
    });
  });

  it('requires explicit confirmation before signing', async () => {
    const onSign = jest.fn();
    render(<TransactionBuilder {...defaultProps} onSign={onSign} />);

    fireEvent.change(screen.getByLabelText(/destination/i), {
      target: { value: 'GDESTINATION123' },
    });
    fireEvent.change(screen.getByLabelText(/amount/i), {
      target: { value: '100' },
    });
    fireEvent.click(screen.getByRole('button', { name: /build/i }));

    await waitFor(() => {
      expect(screen.getByRole('button', { name: /sign/i })).toBeDisabled();
    });

    fireEvent.click(screen.getByRole('button', { name: /sign/i }));
    expect(onSign).not.toHaveBeenCalled();

    fireEvent.click(screen.getByLabelText(/confirm/i));
    fireEvent.click(screen.getByRole('button', { name: /sign/i }));

    await waitFor(() => {
      expect(onSign).toHaveBeenCalledTimes(1);
    });
  });

  it('preview matches the built transaction', async () => {
    render(<TransactionBuilder {...defaultProps} />);

    fireEvent.change(screen.getByLabelText(/destination/i), {
      target: { value: 'GDESTINATION123' },
    });
    fireEvent.change(screen.getByLabelText(/amount/i), {
      target: { value: '100' },
    });
    fireEvent.click(screen.getByRole('button', { name: /build/i }));

    await waitFor(() => {
      expect(screen.getByTestId('preview-xdr')).toHaveTextContent(
        'AAAAAgAAAABmockXDR',
      );
    });
  });
});
