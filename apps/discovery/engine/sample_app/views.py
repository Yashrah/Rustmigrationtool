from django.http import HttpResponse

from pricing import line_total
from utils import slug


def home(request):
    return HttpResponse("ok")


def order_detail(request, order_id):
    return HttpResponse(slug("Order %d" % order_id) + str(line_total(1, 9.99)))
