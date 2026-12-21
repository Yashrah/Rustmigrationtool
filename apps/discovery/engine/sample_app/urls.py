from django.urls import include, path

import views

urlpatterns = [
    path("", views.home, name="home"),
    path("orders/<int:order_id>/", views.order_detail, name="order-detail"),
    path("api/", include("api.urls")),
]
