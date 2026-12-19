import { render, screen, fireEvent } from '@testing-library/react';
import Sep24Flow from '../Sep24Flow';
import Sep31PaymentFlow from '../Sep31PaymentFlow';

const VALID_G =
  'GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF';
const VALID_M =
  'MAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB2M';
const VALID_URL = 'https://anchor.example.com';

describe('Sep24Flow validation', () => {
  it('shows inline errors for invalid address, URL and amount', () => {
    render(<Sep24Flow />);

    fireEvent.change(screen.getByLabelText('Anchor URL'), {
      target: { value: 'http://insecure.example.com' },
    });
    fireEvent.change(screen.getByLabelText('Account'), {
      target: { value: 'not-an-address' },
    });
    fireEvent.change(screen.getByLabelText('Amount'), {
      target: { value: '-5' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Continue' }));

    expect(screen.getByText('Enter a valid HTTPS URL')).toBeInTheDocument();
    expect(
      screen.getByText('Enter a valid Stellar address (G... or M...)'),
    ).toBeInTheDocument();
    expect(screen.getByText('Enter a positive amount')).toBeInTheDocument();
    expect(
      screen.queryByText('SEP-24 details validated.'),
    ).not.toBeInTheDocument();
  });

  it('accepts valid G and M addresses with a valid HTTPS URL and amount', () => {
    render(<Sep24Flow />);

    fireEvent.change(screen.getByLabelText('Anchor URL'), {
      target: { value: VALID_URL },
    });
    fireEvent.change(screen.getByLabelText('Account'), {
      target: { value: VALID_G },
    });
    fireEvent.change(screen.getByLabelText('Amount'), {
      target: { value: '100.5' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Continue' }));

    expect(screen.getByText('SEP-24 details validated.')).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText('Account'), {
      target: { value: VALID_M },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Continue' }));

    expect(screen.getByText('SEP-24 details validated.')).toBeInTheDocument();
  });
});

describe('Sep31PaymentFlow validation', () => {
  it('shows inline errors for invalid sender and receiver addresses', () => {
    render(<Sep31PaymentFlow />);

    fireEvent.change(screen.getByLabelText('Anchor URL'), {
      target: { value: VALID_URL },
    });
    fireEvent.change(screen.getByLabelText('Sender'), {
      target: { value: 'bad-sender' },
    });
    fireEvent.change(screen.getByLabelText('Receiver'), {
      target: { value: 'bad-receiver' },
    });
    fireEvent.change(screen.getByLabelText('Amount'), {
      target: { value: '0' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Continue' }));

    expect(
      screen.getAllByText('Enter a valid Stellar address (G... or M...)'),
    ).toHaveLength(2);
    expect(screen.getByText('Enter a positive amount')).toBeInTheDocument();
    expect(
      screen.queryByText('SEP-31 details validated.'),
    ).not.toBeInTheDocument();
  });

  it('accepts valid sender, receiver, URL and amount', () => {
    render(<Sep31PaymentFlow />);

    fireEvent.change(screen.getByLabelText('Anchor URL'), {
      target: { value: VALID_URL },
    });
    fireEvent.change(screen.getByLabelText('Sender'), {
      target: { value: VALID_G },
    });
    fireEvent.change(screen.getByLabelText('Receiver'), {
      target: { value: VALID_M },
    });
    fireEvent.change(screen.getByLabelText('Amount'), {
      target: { value: '2500' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Continue' }));

    expect(screen.getByText('SEP-31 details validated.')).toBeInTheDocument();
  });
});
