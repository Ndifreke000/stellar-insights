import React from 'react';
import { fireEvent, render, waitFor } from '@testing-library/react-native';
import { SearchScreen } from '../SearchScreen';

const mockNavigate = jest.fn();

jest.mock('@react-navigation/native', () => ({
  ...jest.requireActual('@react-navigation/native'),
  useNavigation: () => ({ navigate: mockNavigate }),
}));

jest.mock('@hooks/useCorridorsList', () => ({
  useCorridorsList: () => ({
    corridors: [
      { id: 'c-1', source_asset: 'USDC', destination_asset: 'NGN', success_rate: 97.5 },
    ],
    loading: false,
    warning: null,
  }),
}));

jest.mock('@hooks/useAnchorsList', () => ({
  useAnchorsList: () => ({
    anchors: [{ id: 'a-1', name: 'Cowrie Exchange', status: 'active', stellar_account: 'GABC' }],
    loading: false,
    warning: null,
  }),
}));

describe('SearchScreen', () => {
  beforeEach(() => mockNavigate.mockClear());

  it('searches the API-backed anchors and opens the anchor detail', async () => {
    const { getByPlaceholderText, findByText } = await render(<SearchScreen />);

    await fireEvent.changeText(getByPlaceholderText('Search corridors and anchors...'), 'cowrie');
    await fireEvent.press(await findByText('Cowrie Exchange'));

    await waitFor(() =>
      expect(mockNavigate).toHaveBeenCalledWith('Anchors', {
        screen: 'AnchorDetail',
        params: { anchorId: 'a-1' },
      }),
    );
  });

  it('opens a corridor detail from a corridor match', async () => {
    const { getByPlaceholderText, findByText } = await render(<SearchScreen />);

    await fireEvent.changeText(getByPlaceholderText('Search corridors and anchors...'), 'NGN');
    await fireEvent.press(await findByText('USDC → NGN'));

    await waitFor(() =>
      expect(mockNavigate).toHaveBeenCalledWith('Corridors', {
        screen: 'CorridorDetail',
        params: { corridorId: 'c-1' },
      }),
    );
  });
});
