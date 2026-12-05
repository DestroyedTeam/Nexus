"""Quicksort — in-place, average O(n log n)."""


def quick_sort(items: list, key=None) -> list:
    if key is None:
        key = lambda x: x  # noqa: E731
    arr = list(items)
    _partition(arr, 0, len(arr) - 1, key)
    return arr


def _partition(arr, low, high, key):
    if low >= high:
        return
    pivot = key(arr[(low + high) // 2])
    i, j = low, high
    while i <= j:
        while key(arr[i]) < pivot:
            i += 1
        while key(arr[j]) > pivot:
            j -= 1
        if i <= j:
            arr[i], arr[j] = arr[j], arr[i]
            i += 1
            j -= 1
    _partition(arr, low, j, key)
    _partition(arr, i, high, key)
